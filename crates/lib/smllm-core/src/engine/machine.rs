//! Events fired inside a state machine: the machine's events, and the
//! built-in events `yield`, `pause`, `unmatched`, `changeDirectory`, and
//! `resume` (from a fallback state).

use crate::{
    Error,
    engine::{
        Location, Reply, idle,
        offer::{ParamValue, agent_offers, check_params, for_agent, machine_offers},
        turn::{Entry, Turn},
    },
    host::{HostError, Store},
    model::{ActionDef, Config, Machine},
    prelude::*,
    record::{HistoryEntry, Instance, InstanceKey, Status},
    render::{Block, format_utc, header, quote},
    utils::join,
};

/// Why the held instance cannot be used.
pub(crate) enum Gone {
    /// Its machine isn't in the current config. The engine reports it and
    /// saves nothing, so that a file that is broken for a moment doesn't lose
    /// the session's place.
    Unconfigured(Box<Reply>),
    /// Another session holds it, or it is no longer active or present (AGT-10).
    Moved(Box<Reply>),
}

impl Gone {
    pub(crate) fn reply(self) -> Reply {
        match self {
            Gone::Unconfigured(r) | Gone::Moved(r) => *r,
        }
    }
}

/// Handle an event while the held instance is gone. `enter` is an event of
/// idle, and a gone instance leaves the session in idle: after a move,
/// `enter` fires from idle, because the reply already said that the session
/// is idle. With the machine unconfigured, `pause` and `enter` release the
/// instance and leave its saved state unchanged, so that the session is
/// never stuck. Any other event gets the error reply.
fn when_gone(
    turn: &mut Turn<'_, '_>,
    gone: Gone,
    params: &[(String, ParamValue)],
) -> Result<Reply, Error> {
    let event = turn.event.as_str();
    match gone {
        Gone::Moved(_) if event == "enter" => idle::fire(turn, params),
        Gone::Unconfigured(_) if event == "pause" || event == "enter" => {
            if let Some(key) = turn.session.holding.take() {
                turn.notes.push(format!(
                    "Let go of instance {} of the unconfigured state machine {}; its saved state is unchanged.",
                    key.id, key.machine
                ));
            }
            if event == "enter" {
                return idle::fire(turn, params);
            }
            turn.host.store.put_session(&turn.session)?;
            idle::reply(turn, true, None)
        }
        gone => Ok(gone.reply()),
    }
}

/// The held instance, or why the session can't use it. With `persist`,
/// which event calls and the stop hook set, drop the session to idle in the
/// store when the instance moved. Views never write (AGT-3).
pub(crate) fn held<'c>(
    turn: &mut Turn<'c, '_>,
    persist: bool,
) -> Result<Result<(&'c Machine, Instance), Gone>, Error> {
    let key = turn
        .session
        .holding
        .clone()
        .expect("caller checked holding");
    let Some(machine) = turn.config.machine(&key.machine) else {
        let msg = format!(
            "state machine {} is not configured (its file might have errors); fix the config, or pause",
            key.machine
        );
        return idle::reply(turn, false, Some(msg)).map(|r| Err(Gone::Unconfigured(Box::new(r))));
    };
    let inst = turn.host.store.instance(&key.machine, &key.id)?;
    if turn.audit
        && let Some(i) = &inst
    {
        turn.before = Some(i.state.clone());
    }
    match inst {
        Some(i) if i.held_by(&turn.session.key, Status::Active) => Ok(Ok((machine, i))),
        Some(i) => {
            let kind = &machine.instance.kind;
            let msg = match &i.holder {
                Some(h) if *h != turn.session.key => {
                    format!("{kind} {} moved to session {h}; you are in idle", i.label())
                }
                _ => format!(
                    "{kind} {} is {}; you are in idle",
                    i.label(),
                    i.status.as_str()
                ),
            };
            gone(turn, msg, persist)
        }
        None => gone(
            turn,
            format!("instance {} no longer exists; you are in idle", key.id),
            persist,
        ),
    }
}

/// Instance `key` with its configured machine, when `session` holds it with
/// `status`.
pub(crate) fn owned<'c>(
    config: &'c Config,
    store: &mut dyn Store,
    key: &InstanceKey,
    status: Status,
    session: &str,
) -> Result<Option<(&'c Machine, Instance)>, Error> {
    let Some(machine) = config.machine(&key.machine) else {
        return Ok(None);
    };
    Ok(store
        .instance(&key.machine, &key.id)?
        .filter(|i| i.held_by(session, status))
        .map(|i| (machine, i)))
}

fn gone(
    turn: &mut Turn<'_, '_>,
    msg: String,
    persist: bool,
) -> Result<Result<(&'static Machine, Instance), Gone>, Error> {
    let r = if persist {
        moved(turn, msg)?
    } else {
        idle::reply(turn, false, Some(msg))?
    };
    Ok(Err(Gone::Moved(Box::new(r))))
}

/// Drop to idle with an error (AGT-10).
// sokf-implements: AGT-10_AC-6
pub(crate) fn moved(turn: &mut Turn<'_, '_>, msg: String) -> Result<Reply, Error> {
    // Nothing was entered: drop the prompts this call gathered.
    turn.prompts.clear();
    turn.session.holding = None;
    turn.host.store.put_session(&turn.session)?;
    idle::reply(turn, false, Some(msg))
}

/// The reply to a call with no event: the header, the entry prompts when
/// `entry` is true, and the list of events (AGT-3).
pub(crate) fn view(turn: &mut Turn<'_, '_>, entry: bool) -> Result<Reply, Error> {
    Ok(match held(turn, false)? {
        Ok((machine, inst)) => view_held(turn, machine, &inst, entry),
        Err(gone) => gone.reply(),
    })
}

/// [`view`] of the instance returned by [`held`].
pub(crate) fn view_held(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    inst: &Instance,
    entry: bool,
) -> Reply {
    if entry && let Some(state) = machine.state(&inst.state) {
        turn.entry_prompts(machine, state);
    }
    missing_state_note(turn, machine, inst);
    block(turn, machine, inst, None, entry, true, None)
}

fn missing_state_note(turn: &mut Turn<'_, '_>, machine: &Machine, inst: &Instance) {
    if machine.state(&inst.state).is_none() {
        let names = join(machine.state_names());
        turn.notes.push(format!(
            "Saved state {} no longer exists in {}. Fire pause, then enter with a state: {}.",
            inst.state, machine.id, names
        ));
    }
}

/// A block that opens with the header of the state of `inst` (AGT-1).
pub(crate) fn open(turn: &Turn<'_, '_>, machine: &Machine, inst: &Instance) -> Block {
    Block::open(&header(
        &turn.session.key,
        &machine.id,
        &inst.state,
        inst.visits(&inst.state),
        &machine.instance.kind,
        inst.label(),
    ))
}

// sokf-implements: AGT-1_AC-6
// sokf-implements: AGT-1_AC-7
// sokf-implements: AGT-2_AC-7
/// [`open`], then `Arrived by`, `Params`, the notes, the trace, the
/// failures, and the instance's working directory.
pub(crate) fn head(
    turn: &Turn<'_, '_>,
    machine: &Machine,
    inst: &Instance,
    arrived: Option<&str>,
) -> Block {
    let mut b = open(turn, machine, inst);
    if let Some(a) = arrived {
        b.line(&format!("Arrived by: {a}"));
    }
    if !turn.params.is_empty() {
        let ps: Vec<String> = turn
            .params
            .iter()
            .map(|(k, v)| {
                // A `json` param contains JSON text, which the line shows as
                // JSON, not as a quoted string.
                let json = machine.events.get(&turn.event).is_some_and(|e| {
                    e.params
                        .iter()
                        .any(|p| p.name == *k && p.kind == crate::model::ParamKind::Json)
                });
                if json {
                    format!("{k} = {v}")
                } else {
                    format!("{k} = {}", quote(v))
                }
            })
            .collect();
        b.line(&format!("Params: {}", join(ps.iter().map(String::as_str))));
    }
    b.lines(&turn.notes)
        .lines(&turn.trace)
        .lines(&turn.failures);
    // An instance has no directory to show when its host binds sessions
    // without a folder, as a JavaScript host with no files does (AGT-1).
    let dir = inst.cwd(&turn.session.cwd);
    if !dir.is_empty() {
        b.line(&format!("Directory: {dir}"));
    }
    b
}

/// Render the block of a machine state. The reply is `ok` unless there is
/// an `error`.
fn block(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    inst: &Instance,
    arrived: Option<&str>,
    instructions: bool,
    events: bool,
    error: Option<String>,
) -> Reply {
    let mut b = head(turn, machine, inst, arrived);
    let ok = error.is_none();
    if let Some(e) = &error {
        b.line(&format!("error: {e}"));
    }
    if instructions {
        b.instructions(&turn.prompts);
    }
    if events {
        let offers = agent_offers(machine, machine.state(&inst.state), inst);
        let key = turn.session.key.clone();
        turn.events(&mut b, &key, &offers);
    }
    turn.refusal = error;
    Reply {
        ok,
        session: turn.session.key.clone(),
        location: location(machine, inst),
        text: b.close(),
    }
}

pub(crate) fn location(machine: &Machine, inst: &Instance) -> Location {
    Location {
        machine: Some(machine.id.clone()),
        state: Some(inst.state.clone()),
        instance: Some(inst.id.clone()),
        r#ref: inst.r#ref.clone(),
    }
}

/// Reject a call: the header, `error:`, and the list of events. Nothing
/// changes (AGT-3).
fn reject(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    inst: &Instance,
    msg: String,
) -> Result<Reply, Error> {
    turn.params.clear();
    missing_state_note(turn, machine, inst);
    Ok(block(turn, machine, inst, None, false, true, Some(msg)))
}

/// Fire an event in a machine state.
// sokf-implements: AGT-3_AC-2
pub(crate) fn fire(
    turn: &mut Turn<'_, '_>,
    params: &[(String, ParamValue)],
) -> Result<Reply, Error> {
    let (machine, mut inst) = match held(turn, true)? {
        Ok(p) => p,
        Err(gone) => return when_gone(turn, gone, params),
    };
    let state = machine.state(&inst.state);
    let offers = machine_offers(machine, state, &inst);
    // The host sees every event. The agent's list leaves out the events that
    // only the host fires.
    let as_host = turn.as_host;
    let names = || {
        let shown = offers
            .iter()
            .filter(|o| as_host || for_agent(machine, &o.name));
        join(shown.map(|o| o.name.as_str()))
    };
    // sokf-implements: AGT-3_AC-5
    if !as_host && !for_agent(machine, &turn.event) {
        let msg = format!(
            "{} is an event that only the host fires (offered: {})",
            turn.event,
            names()
        );
        return reject(turn, machine, &inst, msg);
    }
    let Some(offer) = offers.iter().find(|o| o.name == turn.event) else {
        let msg = format!("{} is not offered here (offered: {})", turn.event, names());
        return reject(turn, machine, &inst, msg);
    };
    match check_params(offer, params, turn.host.matcher) {
        Ok(p) => turn.params = p,
        Err(e) => return reject(turn, machine, &inst, e),
    }
    let from = inst.state.clone();
    let event = turn.event.clone();
    match event.as_str() {
        "yield" => {
            turn.session.yielded = true;
            inst.version += 1;
            inst.updated = turn.now;
            if let Err(r) = save(turn, machine, &mut inst, Some(&from), Some(&from))? {
                return Ok(r);
            }
            let mut b = open(turn, machine, &inst);
            b.line(&format!(
                "Yielded: staying in {from}. You can end your turn."
            ));
            Ok(Reply {
                ok: true,
                session: turn.session.key.clone(),
                location: location(machine, &inst),
                text: b.close(),
            })
        }
        "pause" => {
            turn.exit(machine, &mut inst, &from, None);
            inst.status = Status::Paused;
            inst.holder = None;
            turn.session.holding = None;
            turn.notes.push(format!(
                "Paused {} {} at {from}.",
                machine.instance.kind,
                inst.label()
            ));
            leave_to_idle(turn, machine, inst, &from)
        }
        "unmatched" => unmatched(turn, machine, inst, &from),
        "changeDirectory" => change_directory(turn, machine, inst, &from),
        "resume" => {
            let back = inst.resume_state.take().unwrap_or_default();
            if machine.state(&back).is_none() {
                let all = join(machine.state_names());
                let msg = format!(
                    "the interrupted state {back} no longer exists; leave with one of this state's events, or pause and enter with a state: {}",
                    all
                );
                inst.resume_state = Some(back);
                return reject(turn, machine, &inst, msg);
            }
            turn.exit(machine, &mut inst, &from, Some(&back));
            turn.enter(machine, &mut inst, &back, Some(&from), Entry::Return);
            turn.settle(machine, &mut inst);
            commit(turn, machine, inst, Some(&from), "resume".to_string())
        }
        _ => {
            let on = state.and_then(|s| s.on(&event)).expect("offered");
            let Some(t) = turn.pick(&inst, &from, &on.transitions) else {
                let msg = format!("no transition of {event} matched in {from}; nothing changed");
                return reject(turn, machine, &inst, msg);
            };
            // Only the chosen transition's `setRef` counts. The check runs
            // before any action, so that a rejected call changes nothing
            // (AGT-3).
            if t.actions.contains(&ActionDef::SetRef)
                && let Err(msg) = check_set_ref(turn, machine, &inst)
            {
                return reject(turn, machine, &inst, msg);
            }
            // Leaving a fallback state ends the detour. A transition back
            // into the fallback state keeps the state that `resume` returns
            // to.
            if machine.state(&inst.state).is_some_and(|s| s.fallback)
                && t.target.as_deref().is_some_and(|to| to != inst.state)
            {
                inst.resume_state = None;
            }
            turn.take(machine, &mut inst, &from, t);
            turn.settle(machine, &mut inst);
            commit(
                turn,
                machine,
                inst,
                Some(&from),
                format!("{event} from {from}"),
            )
        }
    }
}

/// `changeDirectory`: move the instance's working directory to the event's
/// `cwd` param, which the host resolves against the current directory and
/// admits, without leaving the state, running an action, or counting a
/// visit (AGT-13).
// sokf-implements: AGT-13_AC-2
// sokf-implements: AGT-13_AC-3
fn change_directory(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    mut inst: Instance,
    from: &str,
) -> Result<Reply, Error> {
    // An instance saved by an earlier release has no directory. Its current
    // directory is the session's folder, as the host admits it, so that a
    // move to that folder changes nothing.
    let old = inst.cwd.clone().unwrap_or_else(|| turn.session_dir());
    let want = turn
        .params
        .first()
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let new = match turn.admit(&old, &want) {
        Ok(d) => d,
        Err(e) => return reject(turn, machine, &inst, e),
    };
    if new == old {
        // The directory stays the same. Only the session is saved, because
        // the fire cleared its flags `blocked` and `released` (AGT-13, AGT-8).
        turn.host.store.put_session(&turn.session)?;
        turn.params.clear();
        return Ok(block(turn, machine, &inst, None, false, true, None));
    }
    turn.notes.push(format!("Moved: {old} → {new}"));
    inst.cwd = Some(new);
    inst.version += 1;
    inst.updated = turn.now;
    if let Err(r) = save(turn, machine, &mut inst, Some(from), Some(from))? {
        return Ok(r);
    }
    // The reply shows the move, not the param that asked for it.
    turn.params.clear();
    Ok(block(turn, machine, &inst, None, false, true, None))
}

/// Check that `setRef` runs once, with a ref that no other instance has.
/// Setting the ref that the instance already has changes nothing (AGT-10).
// sokf-implements: AGT-10_AC-4
fn check_set_ref(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    inst: &Instance,
) -> Result<(), String> {
    let kind = &machine.instance.kind;
    let param = &machine.instance.ref_param;
    let Some((_, value)) = turn.params.iter().find(|(n, _)| n == param) else {
        return Err(format!("{} needs param {param}", turn.event));
    };
    match &inst.r#ref {
        Some(r) if r == value => return Ok(()),
        Some(r) => {
            return Err(format!(
                "{kind} {} already has ref {r}, and smllm sets a ref only once",
                inst.id
            ));
        }
        None => {}
    }
    // Check whether another instance has the value as its ref or as its id.
    let store = &mut turn.host.store;
    let other = |found: Option<Instance>| found.is_some_and(|i| i.id != inst.id);
    let taken = other(
        store
            .instance_by_ref(&machine.id, value)
            .map_err(|e| e.to_string())?,
    ) || other(
        store
            .instance(&machine.id, value)
            .map_err(|e| e.to_string())?,
    );
    if taken {
        return Err(format!(
            "another {kind} of {} already has ref {value}",
            machine.id
        ));
    }
    Ok(())
}

/// `unmatched`: go to the fallback state, or interrupt the instance and go
/// to idle (AGT-7).
// sokf-implements: AGT-7_AC-1
fn unmatched(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    mut inst: Instance,
    from: &str,
) -> Result<Reply, Error> {
    if let Some(fb) = machine.fallback()
        && fb.name != from
    {
        turn.exit(machine, &mut inst, from, Some(&fb.name));
        inst.resume_state = Some(from.to_string());
        turn.enter(machine, &mut inst, &fb.name, Some(from), Entry::Move);
        turn.settle(machine, &mut inst);
        return commit(
            turn,
            machine,
            inst,
            Some(from),
            format!("unmatched from {from}"),
        );
    }
    turn.exit(machine, &mut inst, from, None);
    inst.status = Status::Interrupted;
    let key = inst.key();
    // A session has one interrupted slot, so an older interrupted instance
    // is paused.
    if let Some(old) = turn.session.interrupted.replace(key.clone())
        && old != key
        && let Some(mut o) = turn.host.store.instance(&old.machine, &old.id)?
        && o.held_by(&turn.session.key, Status::Interrupted)
    {
        o.status = Status::Paused;
        o.holder = None;
        if o.cwd.is_none() {
            o.cwd = Some(turn.session_dir());
        }
        o.version += 1;
        o.updated = turn.now;
        // A conflict means that another session changed the older instance
        // in the meantime: leave it as it is.
        match turn.host.store.put_instance(&o) {
            Ok(()) => turn
                .notes
                .push(format!("Paused the previously interrupted {}.", o.label())),
            Err(HostError::Conflict) => {}
            Err(e) => return Err(e.into()),
        }
    }
    turn.session.holding = None;
    turn.notes.push(format!(
        "Interrupted {} {} at {from}. Handle the request, then fire resume from idle.",
        machine.instance.kind,
        inst.label()
    ));
    leave_to_idle(turn, machine, inst, from)
}

fn leave_to_idle(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    mut inst: Instance,
    from: &str,
) -> Result<Reply, Error> {
    inst.version += 1;
    inst.updated = turn.now;
    if let Err(r) = save(turn, machine, &mut inst, Some(from), None)? {
        return Ok(r);
    }
    idle::reply(turn, true, None)
}

/// Save the instance, its history, and the session. Returns `Err(reply)`
/// when another session wrote first (AGT-10).
// sokf-implements: AGT-10_AC-7
pub(crate) fn save(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    inst: &mut Instance,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Result<(), Reply>, Error> {
    // An instance saved by an earlier release has no directory, and gets the
    // session's folder, where its commands ran (AGT-10).
    if inst.cwd.is_none() {
        inst.cwd = Some(turn.session_dir());
    }
    match turn.host.store.put_instance(inst) {
        Ok(()) => {}
        Err(HostError::Conflict) => {
            let msg = format!(
                "another session changed {} {}; you are in idle",
                machine.instance.kind,
                inst.label()
            );
            return moved(turn, msg).map(Err);
        }
        Err(e) => return Err(e.into()),
    }
    // sokf-implements: AGT-1_AC-3
    let trace = turn.trace_lines();
    let entry = HistoryEntry {
        at: turn.now,
        session: turn.session.key.clone(),
        event: turn.event.clone(),
        from: from.map(ToString::to_string),
        to: to.map(ToString::to_string),
        params: turn
            .params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        trace,
    };
    turn.host
        .store
        .append_history(&inst.machine, &inst.id, &entry)?;
    if turn.audit {
        turn.logged = Some(entry.trace);
    }
    turn.host.store.put_session(&turn.session)?;
    Ok(Ok(()))
}

/// Finish a transition. In a final state, complete the instance and go to
/// idle (AGT-5). Otherwise, show the entry block of the instance's state.
// sokf-implements: AGT-5_AC-5
pub(crate) fn commit(
    turn: &mut Turn<'_, '_>,
    machine: &Machine,
    mut inst: Instance,
    from: Option<&str>,
    mut arrived: String,
) -> Result<Reply, Error> {
    if !turn.passed.is_empty() {
        arrived.push_str(&format!(
            " via {}",
            join(turn.passed.iter().map(String::as_str))
        ));
    }
    let is_final = machine.state(&inst.state).is_some_and(|s| s.is_final);
    if is_final {
        inst.status = Status::Completed;
        inst.holder = None;
        turn.session.holding = None;
    }
    turn.session.yielded = false;
    inst.version += 1;
    inst.updated = turn.now;
    let to = inst.state.clone();
    if let Err(r) = save(turn, machine, &mut inst, from, Some(&to))? {
        return Ok(r);
    }
    if is_final {
        return idle::after_final(turn, machine, &inst, arrived);
    }
    Ok(block(
        turn,
        machine,
        &inst,
        Some(&arrived),
        true,
        false,
        None,
    ))
}

/// `Took over from session K (last active …)` for the header (AGT-11).
// sokf-implements: AGT-11_AC-1
pub(crate) fn takeover_note(turn: &mut Turn<'_, '_>, holder: &str) -> Result<String, Error> {
    let last = turn.host.store.session(holder)?.map(|s| s.last_active);
    Ok(match last {
        Some(t) => format!(
            "Took over from session {holder} (last active {})",
            format_utc(t)
        ),
        None => format!("Took over from session {holder}"),
    })
}
