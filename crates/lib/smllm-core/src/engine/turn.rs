//! The working state of one engine call, and the code that takes
//! transitions, with their guards, `always` chains, and visits. An external
//! transition runs the exit lists, then its actions, then the entry lists
//! (AGT-3, DEC, ACT).

use crate::{
    engine::Offer,
    host::{Call, Host},
    model::{ActionDef, Config, GuardDef, Machine, Position, Prompt, State, Transition, Value},
    prelude::*,
    record::{Instance, InstanceKey, Session},
    render::Block,
    utils::{SmallMap, join_with},
};

/// The longest `always` chain before the engine stops it (AGT-5).
pub(crate) const ALWAYS_CAP: usize = 32;

/// The working state of one call.
pub(crate) struct Turn<'a, 'h> {
    pub config: &'a Config,
    pub host: &'a mut Host<'h>,
    pub session: Session,
    pub now: u64,
    /// The event being fired.
    pub event: String,
    /// Its checked params.
    pub params: Vec<(String, String)>,
    /// The lines after the header, such as a takeover or a reopen.
    pub notes: Vec<String>,
    /// Guard results (AGT-1).
    pub trace: Vec<String>,
    /// The `always` states passed through.
    pub passed: Vec<String>,
    /// The failed actions (AGT-6).
    pub failures: Vec<String>,
    /// The prompt text, gathered in order (AGT-6).
    pub prompts: Vec<String>,
    /// True when a keyless `enter` made the session. The session is saved
    /// only if the call is accepted, so a rejection must not show its key
    /// (AGT-3).
    pub unsaved: bool,
    /// True when the host fires the event, through `fire_as_host` (ENG-6).
    pub as_host: bool,
    /// True when the engine runs under a harness, so that no host fires
    /// events (ENG-6).
    pub under_harness: bool,
    /// True when the store keeps an audit entry of this call (ENG-11). Only
    /// then does the turn keep `held`, `before`, `offered`, and `logged`.
    pub audit: bool,
    /// The instance held by the session when the call began.
    pub held: Option<InstanceKey>,
    /// That instance's state when the call began, after the engine reads it.
    pub before: Option<String>,
    /// The names of the events offered by the reply.
    pub offered: Vec<String>,
    /// The trace of the history entry written by the call.
    pub logged: Option<Vec<String>>,
    /// The error line of the reply: why the call was refused.
    pub refusal: Option<String>,
}

/// The name of a param in the environment, such as `ISSUE_ID` for
/// `issueId`.
pub(crate) fn env_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && prev_lower {
            out.push('_');
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(if c.is_ascii_alphanumeric() {
            c.to_ascii_uppercase()
        } else {
            '_'
        });
    }
    out
}

/// How an instance enters a state (`AGT-5`).
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    /// The instance moves into the state: through a transition, `unmatched`
    /// into the fallback state, or an `enter` that starts the instance or
    /// gives `state`. The engine counts a visit and runs every entry action.
    Move,
    /// The instance returns to its saved state: through `resume`, or an
    /// `enter` that continues it or takes it over there. The instance keeps
    /// its visits, and the engine shows only the prompts of the entry actions.
    Return,
}

/// Where an action list comes from, for failure messages.
pub(crate) struct ListLabel<'s> {
    pub what: &'s str,
    /// The state for `SMLLM_STATE`.
    pub state: &'s str,
    pub from: Option<&'s str>,
    pub to: Option<&'s str>,
}

impl<'a, 'h> Turn<'a, 'h> {
    pub(crate) fn new(
        config: &'a Config,
        host: &'a mut Host<'h>,
        session: Session,
        event: &str,
    ) -> Self {
        let now = host.clock.now_ms();
        Self {
            config,
            host,
            session,
            now,
            event: event.to_string(),
            params: Vec::new(),
            notes: Vec::new(),
            trace: Vec::new(),
            passed: Vec::new(),
            failures: Vec::new(),
            prompts: Vec::new(),
            unsaved: false,
            as_host: false,
            under_harness: false,
            audit: false,
            held: None,
            before: None,
            offered: Vec::new(),
            logged: None,
            refusal: None,
        }
    }

    /// The notes, the states passed through, the guard results, and the
    /// failures: the trace of a history or audit entry (AGT-1).
    pub(crate) fn trace_lines(&self) -> Vec<String> {
        let mut trace = self.notes.clone();
        for p in &self.passed {
            trace.push(format!("Passed through: {p}"));
        }
        trace.extend(self.trace.iter().cloned());
        trace.extend(self.failures.iter().cloned());
        trace
    }

    /// Write the list of `offers` to `b`, and keep their names for the
    /// audit.
    pub(crate) fn events(&mut self, b: &mut Block, key: &str, offers: &[Offer]) {
        if self.audit {
            for o in offers {
                self.offered.push(o.name.clone());
            }
        }
        b.events(key, offers);
    }

    /// `dir`, resolved against `base`, as the host admits it, or the host's
    /// reason for a refusal. For a host without [`Directories`], `dir` as
    /// given (ENG-4).
    ///
    /// [`Directories`]: crate::host::Directories
    // sokf-implements: ENG-4_AC-6
    // sokf-implements: ENG-4_AC-7
    pub(crate) fn admit(&self, base: &str, dir: &str) -> Result<String, String> {
        match self.host.dirs {
            Some(d) => d.admit(&self.session, base, dir),
            None => Ok(dir.to_string()),
        }
    }

    /// The session's working folder as the host admits it, or as it is
    /// when the host refuses it, for an instance saved by an earlier release
    /// without a directory (AGT-10).
    pub(crate) fn session_dir(&self) -> String {
        let base = &self.session.cwd;
        self.admit(base, base).unwrap_or_else(|_| base.clone())
    }

    /// The command environment (ENG-4, CLI-11).
    // sokf-implements: ENG-4_AC-4
    pub(crate) fn env(
        &self,
        inst: &Instance,
        state: &str,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Vec<(String, String)> {
        let mut env = vec![
            ("SMLLM_SESSION".to_string(), self.session.key.clone()),
            ("SMLLM_MACHINE".to_string(), inst.machine.clone()),
            ("SMLLM_STATE".to_string(), state.to_string()),
            ("SMLLM_EVENT".to_string(), self.event.clone()),
            ("SMLLM_INSTANCE".to_string(), inst.id.clone()),
            (
                "SMLLM_REF".to_string(),
                inst.r#ref.clone().unwrap_or_default(),
            ),
        ];
        if let Some(f) = from {
            env.push(("SMLLM_FROM".to_string(), f.to_string()));
        }
        if let Some(t) = to {
            env.push(("SMLLM_TO".to_string(), t.to_string()));
        }
        for (k, v) in &self.params {
            env.push((format!("SMLLM_PARAM_{}", env_name(k)), v.clone()));
        }
        env
    }

    /// Evaluate a guard, and record the result in the trace (CLI-11, AGT-1).
    fn guard(&mut self, inst: &Instance, state: &str, guard: &GuardDef) -> bool {
        match guard {
            GuardDef::Visits { state: s, at_least } => {
                let n = inst.visits(s);
                let ok = n >= *at_least;
                self.trace.push(format!(
                    "Guard: visits {s} ≥ {at_least} → {ok} (visits: {n})"
                ));
                ok
            }
            GuardDef::Host { kind, params } => {
                let env = self.env(inst, state, None, None);
                let out = self.host.guards.check(&Call {
                    machine: &inst.machine,
                    kind,
                    params,
                    env: &env,
                    cwd: inst.cwd(&self.session.cwd),
                });
                let mut line = format!("Guard: {} → {}", describe(kind, params), out.ok);
                if !out.detail.is_empty() {
                    line.push_str(&format!(" ({})", out.detail));
                }
                self.trace.push(line);
                out.ok
            }
        }
    }

    /// The first transition whose guard passes (AGT-5).
    // sokf-implements: AGT-5_AC-2
    pub(crate) fn pick<'t>(
        &mut self,
        inst: &Instance,
        state: &str,
        candidates: &'t [Transition],
    ) -> Option<&'t Transition> {
        for t in candidates {
            match &t.guard {
                None => return Some(t),
                Some(g) => {
                    if self.guard(inst, state, g) {
                        return Some(t);
                    }
                }
            }
        }
        None
    }

    /// Run one action list: run its commands now, and gather its prompts. A
    /// failed command skips the rest of the list's commands (AGT-6).
    // sokf-implements: AGT-6_AC-3
    // sokf-implements: AGT-6_AC-4
    pub(crate) fn run(&mut self, inst: &mut Instance, list: &[ActionDef], label: &ListLabel<'_>) {
        let mut failed = false;
        for (i, action) in list.iter().enumerate() {
            match action {
                ActionDef::Prompt(p) => self.prompt(p),
                ActionDef::SetRef => {
                    // Checked before the transition was taken (AGT-10).
                    let param = self
                        .config
                        .machine(&inst.machine)
                        .map(|m| m.instance.ref_param.clone())
                        .unwrap_or_default();
                    if let Some((_, v)) = self.params.iter().find(|(n, _)| *n == param) {
                        inst.r#ref = Some(v.clone());
                    }
                }
                ActionDef::Host { kind, params } => {
                    if failed {
                        continue;
                    }
                    let env = self.env(inst, label.state, label.from, label.to);
                    let out = self.host.actions.run(&Call {
                        machine: &inst.machine,
                        kind,
                        params,
                        env: &env,
                        cwd: inst.cwd(&self.session.cwd),
                    });
                    if !out.ok {
                        failed = true;
                        self.failures.push(format!(
                            "Action failed: {}[{i}] {}: {}",
                            label.what, kind, out.detail
                        ));
                    }
                }
            }
        }
    }

    // sokf-implements: AGT-1_AC-5
    // sokf-implements: ENG-4_AC-3
    pub(crate) fn prompt(&mut self, prompt: &Prompt) {
        match prompt {
            Prompt::Text(t) => self.prompts.push(t.clone()),
            Prompt::File(f) | Prompt::DefaultFile(f) => match self.host.source.read(f) {
                Ok(Some(t)) => self.prompts.push(t),
                Ok(None) if matches!(prompt, Prompt::DefaultFile(_)) => {}
                Ok(None) => self.failures.push(format!("Prompt failed: {f}: not found")),
                Err(e) => self.failures.push(format!("Prompt failed: {f}: {e}")),
            },
        }
    }

    /// Enter `name`. A move counts the visit, then runs the `entry` lists:
    /// the shared lists before, the state's list, and the shared lists
    /// after. A return keeps the visits, and gathers only the prompts of the
    /// same lists, in the same order (`AGT-5`, `AGT-6`).
    // sokf-implements: AGT-5_AC-4
    // sokf-implements: AGT-5_AC-6
    // sokf-implements: AGT-6_AC-5
    pub(crate) fn enter(
        &mut self,
        machine: &Machine,
        inst: &mut Instance,
        name: &str,
        from: Option<&str>,
        entry: Entry,
    ) {
        inst.state = name.to_string();
        // A saved state that the machine has since made final is entered
        // as a move, so that its entry actions run before the instance
        // completes (AGT-5_AC-5).
        let state = machine.state(name);
        let entry = match entry {
            Entry::Return if state.is_some_and(|s| s.is_final) => Entry::Move,
            e => e,
        };
        match entry {
            Entry::Move => {
                let n = inst.visits(name) + 1;
                inst.visits.insert(name, n);
                self.run_lists(machine, inst, name, true, from, Some(name));
            }
            Entry::Return => {
                if let Some(state) = state {
                    self.entry_prompts(machine, state);
                }
            }
        }
    }

    /// Gather the state's entry prompts again, shared ones included, without
    /// running its other actions.
    pub(crate) fn entry_prompts(&mut self, machine: &Machine, state: &State) {
        for (_, list) in lists(machine, &state.name, &state.entry, true) {
            for a in list {
                if let ActionDef::Prompt(p) = a {
                    self.prompt(p);
                }
            }
        }
    }

    /// Leave `name`: run the `exit` lists: the shared lists before, the
    /// state's list, and the shared lists after.
    pub(crate) fn exit(
        &mut self,
        machine: &Machine,
        inst: &mut Instance,
        name: &str,
        to: Option<&str>,
    ) {
        self.run_lists(machine, inst, name, false, Some(name), to);
    }

    /// Run the `entry` (or `exit`) lists of state `name`, shared ones included.
    fn run_lists(
        &mut self,
        machine: &Machine,
        inst: &mut Instance,
        name: &str,
        entry: bool,
        from: Option<&str>,
        to: Option<&str>,
    ) {
        let Some(state) = machine.state(name) else {
            return;
        };
        let own = if entry { &state.entry } else { &state.exit };
        for (what, list) in lists(machine, name, own, entry) {
            self.run(
                inst,
                list,
                &ListLabel {
                    what: &what,
                    state: name,
                    from,
                    to,
                },
            );
        }
    }

    /// Take a picked transition from `source` (AGT-6). An external
    /// transition runs the exit lists, its actions, and the entry lists. A
    /// transition without a target, or a self transition without `reenter`,
    /// runs only its actions (AGT-5).
    // sokf-implements: AGT-6_AC-2
    // sokf-implements: AGT-5_AC-1
    pub(crate) fn take(
        &mut self,
        machine: &Machine,
        inst: &mut Instance,
        source: &str,
        t: &Transition,
    ) {
        let target = t.target.as_deref();
        let external = match target {
            None => false,
            Some(tg) => tg != source || t.reenter,
        };
        let what = format!("{source} transition actions");
        let label = |what| ListLabel {
            what,
            state: source,
            from: Some(source),
            to: target,
        };
        if !external {
            self.run(inst, &t.actions, &label(&what));
            return;
        }
        let target = target.unwrap_or(source);
        self.exit(machine, inst, source, Some(target));
        self.run(inst, &t.actions, &label(&what));
        self.enter(machine, inst, target, Some(source), Entry::Move);
    }

    /// Leave eventless states until the instance is in a state without
    /// `always` (AGT-5).
    // sokf-implements: AGT-5_AC-3
    pub(crate) fn settle(&mut self, machine: &Machine, inst: &mut Instance) {
        for _ in 0..ALWAYS_CAP {
            let current = inst.state.clone();
            let Some(state) = machine.state(&current) else {
                return;
            };
            if state.always.is_empty() {
                return;
            }
            let Some(t) = self.pick(inst, &current, &state.always) else {
                self.failures.push(format!(
                    "No always transition of {current} matched; stopped there"
                ));
                return;
            };
            self.passed.push(current.clone());
            self.take(machine, inst, &current, t);
        }
        self.failures.push(format!(
            "Stopped after {ALWAYS_CAP} always transitions; check for a loop"
        ));
    }
}

/// The shared lists before, the state's list, and the shared lists after,
/// each with its label.
pub(crate) fn lists<'m>(
    machine: &'m Machine,
    state: &str,
    own: &'m [ActionDef],
    entry: bool,
) -> Vec<(String, &'m [ActionDef])> {
    let kind = if entry { "entry" } else { "exit" };
    let shared = |pos: Position| {
        machine
            .shared
            .iter()
            .enumerate()
            .filter(move |(_, s)| s.position == pos && s.states.iter().any(|n| n == state))
            .map(move |(i, s)| {
                let list: &[ActionDef] = if entry { &s.entry } else { &s.exit };
                (format!("sharedActions[{i}] {kind}"), list)
            })
    };
    let mut out: Vec<(String, &[ActionDef])> = shared(Position::Before).collect();
    out.push((format!("{state} {kind}"), own));
    out.extend(shared(Position::After));
    out
}

/// A host call as the trace shows it, such as `` command `cargo test` `` or
/// `command [cargo test]`.
fn describe(kind: &str, params: &SmallMap<Value>) -> String {
    match params.get("run") {
        Some(Value::Str(s)) => format!("{kind} `{s}`"),
        Some(Value::List(l)) => format!(
            "{kind} [{}]",
            join_with(&mut l.iter().map(String::as_str), " ")
        ),
        _ => kind.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_names_are_screaming_snake() {
        assert_eq!(env_name("issueId"), "ISSUE_ID");
        assert_eq!(env_name("summary"), "SUMMARY");
        assert_eq!(env_name("a-b2C"), "A_B2_C");
    }

    #[test]
    fn describe_shows_the_command() {
        let mut p = SmallMap::new();
        assert_eq!(describe("command", &p), "command");
        p.insert("run", Value::Str("x y".into()));
        assert_eq!(describe("command", &p), "command `x y`");
        p.insert("run", Value::List(vec!["x".into(), "y".into()]));
        assert_eq!(describe("command", &p), "command [x y]");
    }
}
