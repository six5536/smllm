//! The engine's public protocol (ENG-1): `bind`, `view`, `call`, `menu`,
//! `fire`, `fire_as_host`, `stop`, and `prompt_submitted`. The engine audits
//! each call that drives a session (ENG-11).

#[cfg(feature = "serde")]
use serde::Serialize;

use crate::{
    engine::{
        ParamValue,
        audit::{self, Ask},
        idle, machine,
        turn::Turn,
    },
    host::{Action, Guard, Host, HostError, Matcher},
    model::{ActionDef, Config, GuardDef, Transition},
    prelude::*,
    record::Session,
};

/// The Crockford base32 alphabet, in lower case, without i, l, o, and u.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// An engine failure: a call that the engine couldn't serve. A rejected
/// event isn't an error, but a [`Reply`] with `ok: false`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No session has this key (AGT-3).
    UnknownSession(String),
    /// No key given, and the event cannot bind one (AGT-3).
    MissingSession,
    /// The store failed.
    Host(HostError),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::UnknownSession(k) => {
                // The key is the caller's input: keep it on one line (AGT-1).
                let mut key = String::new();
                crate::render::push_safe(&mut key, k);
                write!(
                    f,
                    "no smllm session {key}: pass the key shown in the latest <smllm> header, or \
                     fire enter with no session to start a new one"
                )
            }
            Error::MissingSession => f.write_str(
                "no session given: pass the key shown in the latest <smllm> header, or fire \
                 enter with no session to start a new one",
            ),
            Error::Host(e) => write!(f, "store: {e}"),
        }
    }
}

#[cfg(feature = "std")]
extern crate std;
#[cfg(feature = "std")]
impl std::error::Error for Error {}

impl From<HostError> for Error {
    fn from(e: HostError) -> Self {
        Error::Host(e)
    }
}

/// Where a session is after a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize), serde(rename_all = "camelCase"))]
pub struct Location {
    /// The state machine, or `None` in idle.
    pub machine: Option<String>,
    /// The state.
    pub state: Option<String>,
    /// The instance id.
    pub instance: Option<String>,
    /// The instance ref.
    #[cfg_attr(feature = "serde", serde(rename = "ref"))]
    pub r#ref: Option<String>,
}

/// The answer to a call: the text for the agent, and where the session is
/// after the call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize), serde(rename_all = "camelCase"))]
pub struct Reply {
    /// False when the event was rejected or the instance moved (exit 1).
    pub ok: bool,
    /// The session key.
    pub session: String,
    /// Where the session is now.
    pub location: Location,
    /// The `<smllm>` text for the agent.
    pub text: String,
}

/// The stop hook's decision (AGT-8..6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Let the turn end.
    Allow,
    /// Block the end of the turn with this list of events.
    Block(String),
    /// The turn already continued because of a stop hook, and the agent
    /// still fired no event: let the turn end, and show the list elsewhere
    /// (AGT-8).
    Runaway(String),
}

/// How a session is bound (ENG-1).
#[derive(Debug, Clone, Default)]
pub struct Bind<'s> {
    /// The harness's name, such as `claude` or `none`.
    pub harness: &'s str,
    /// The harness's session id, when it has one.
    pub host_session: Option<&'s str>,
    /// The working directory.
    pub cwd: &'s str,
    /// The config files, recorded on the session (STORE-2).
    pub configs: &'s [String],
}

/// The engine: a config, and the protocol over a [`Host`].
#[derive(Debug, Clone)]
pub struct Engine {
    config: Config,
    /// Made by [`Engine::for_harness`]: no host fires events (ENG-6).
    under_harness: bool,
}

// sokf-implements: ENG-1_AC-1
impl Engine {
    /// An engine for `config`, in a host that can fire the host-only events
    /// of its machines through [`Engine::fire_as_host`].
    pub fn new(config: Config) -> Self {
        Self {
            config,
            under_harness: false,
        }
    }

    /// An engine for `config` under a harness, such as Claude Code, where
    /// only the agent fires events: it refuses to start an instance of a
    /// machine with host-only events, because nothing could fire them
    /// (ENG-6).
    pub fn for_harness(config: Config) -> Self {
        Self {
            config,
            under_harness: true,
        }
    }

    /// The config.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The guard and action kinds of the config that `guards` and `actions`
    /// can't run (ENG-4).
    // sokf-implements: ENG-4_AC-2
    // sokf-implements: ENG-4_AC-1
    pub fn unsupported(&self, guards: &dyn Guard, actions: &dyn Action) -> Vec<String> {
        let mut out = Vec::new();
        let mut note = |m: &str, s: &str, what: &str, kind: &str| {
            let line = format!("{m}.{s}: this host cannot run {what} type {kind}");
            if !out.contains(&line) {
                out.push(line);
            }
        };
        let action_list =
            |list: &[ActionDef], m: &str, s: &str, note: &mut dyn FnMut(&str, &str, &str, &str)| {
                for a in list {
                    if let ActionDef::Host { kind, .. } = a
                        && !actions.supports(kind)
                    {
                        note(m, s, "action", kind);
                    }
                }
            };
        let transition =
            |t: &Transition, m: &str, s: &str, note: &mut dyn FnMut(&str, &str, &str, &str)| {
                if let Some(GuardDef::Host { kind, .. }) = &t.guard
                    && !guards.supports(kind)
                {
                    note(m, s, "guard", kind);
                }
                action_list(&t.actions, m, s, note);
            };
        for m in &self.config.machines {
            for sh in &m.shared {
                action_list(&sh.entry, &m.id, "sharedActions", &mut note);
                action_list(&sh.exit, &m.id, "sharedActions", &mut note);
            }
            for s in &m.states {
                action_list(&s.entry, &m.id, &s.name, &mut note);
                action_list(&s.exit, &m.id, &s.name, &mut note);
                for o in &s.on {
                    for t in &o.transitions {
                        transition(t, &m.id, &s.name, &mut note);
                    }
                }
                for t in &s.always {
                    transition(t, &m.id, &s.name, &mut note);
                }
            }
        }
        out
    }

    // sokf-implements: ENG-4_AC-5
    /// The `json` params with a schema that `matcher` can't check, whose
    /// values the engine then accepts unchecked (ENG-4).
    pub fn unchecked_schemas(&self, matcher: &dyn Matcher) -> Vec<String> {
        if matcher.checks_json() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for m in &self.config.machines {
            for (name, e) in m.events.iter() {
                for p in e.params.iter().filter(|p| p.schema.is_some()) {
                    out.push(format!(
                        "{}.{name}.{}: this host cannot check the schema of a json param",
                        m.id, p.name
                    ));
                }
            }
        }
        out
    }

    /// Bind a harness session: reuse its key, or create a session in idle.
    /// Returns the current entry block, for a session start, a resume, or a
    /// compaction.
    // sokf-implements: ENG-2_AC-1
    pub fn bind(&self, host: &mut Host<'_>, bind: &Bind<'_>) -> Result<Reply, Error> {
        let mut ask = Ask::agent("bind");
        if let Some(hs) = bind.host_session
            && let Some(key) = host.store.binding(bind.harness, hs)?
            && host.store.session(&key)?.is_some()
        {
            return self.show(host, &key, true, Some(ask));
        }
        let session = self.new_session(host, bind)?;
        if let Some(hs) = bind.host_session {
            host.store.put_binding(bind.harness, hs, &session.key)?;
        }
        let key = session.key.clone();
        host.store.put_session(&session)?;
        ask.created = true;
        self.show(host, &key, true, Some(ask))
    }

    // sokf-implements: ENG-2_AC-2
    fn new_session(&self, host: &mut Host<'_>, bind: &Bind<'_>) -> Result<Session, Error> {
        let key = loop {
            let k = format!("sm-{}", random_id(host, 6));
            if host.store.session(&k)?.is_none() {
                break k;
            }
        };
        let now = host.clock.now_ms();
        Ok(Session {
            key,
            harness: bind.harness.to_string(),
            host_session: bind.host_session.map(ToString::to_string),
            cwd: bind.cwd.to_string(),
            configs: bind.configs.to_vec(),
            created: now,
            last_active: now,
            ..Session::default()
        })
    }

    fn session(&self, host: &mut Host<'_>, key: &str) -> Result<Session, Error> {
        host.store
            .session(key)?
            .ok_or_else(|| Error::UnknownSession(key.to_string()))
    }

    /// Where session `key` is, with its entry block and its list of events,
    /// for a host that shows a session to its user. Changes nothing (AGT-3),
    /// and records no audit entry. The agent looks with [`Engine::call`] and
    /// no event.
    // sokf-implements: AGT-3_AC-1
    // sokf-implements: ENG-11_AC-6
    pub fn view(&self, host: &mut Host<'_>, key: &str) -> Result<Reply, Error> {
        self.show(host, key, true, None)
    }

    /// Answer a tool call (WASM-1). With no event, show the session, which
    /// needs a key. With an event, fire it. Every host passes the agent's
    /// tool arguments to this method.
    // sokf-implements: WASM-1_AC-2
    pub fn call(
        &self,
        host: &mut Host<'_>,
        key: Option<&str>,
        event: Option<&str>,
        params: &[(String, ParamValue)],
        bind: &Bind<'_>,
    ) -> Result<Reply, Error> {
        match event {
            None => {
                let key = key.ok_or(Error::MissingSession)?;
                self.show(host, key, true, Some(Ask::agent("view")))
            }
            Some(ev) => self.fire(host, key, ev, params, bind),
        }
    }

    /// The list of events for the current state, which is the stop hook's
    /// text.
    pub fn menu(&self, host: &mut Host<'_>, key: &str) -> Result<Reply, Error> {
        self.show(host, key, false, Some(Ask::agent("menu")))
    }

    /// Where session `key` is, and in a machine state, its entry prompts
    /// when `entry` is true. Records an audit entry when `ask` gives the
    /// call.
    fn show(
        &self,
        host: &mut Host<'_>,
        key: &str,
        entry: bool,
        ask: Option<Ask<'_>>,
    ) -> Result<Reply, Error> {
        let session = self.session(host, key)?;
        let mut turn = Turn::new(&self.config, host, session, "");
        if ask.is_some() {
            audit::begin(&mut turn);
        }
        let reply = if turn.session.holding.is_some() {
            machine::view(&mut turn, entry)?
        } else {
            idle::reply(&mut turn, true, None)?
        };
        if let Some(ask) = ask {
            let outcome = audit::outcome(reply.ok);
            audit::record(&mut turn, &ask, outcome, &reply.location, &reply.text)?;
        }
        Ok(reply)
    }

    /// Fire `event` with `params` for the agent (AGT-3). With no key, only
    /// `enter` can bind a new session, for harnesses without hooks (AGT-3).
    /// An event that the machine marks with `source: host` is refused: the
    /// host fires it through [`Engine::fire_as_host`]. A host that fires an
    /// event that its agent chose calls this method.
    // sokf-implements: AGT-3_AC-4
    pub fn fire(
        &self,
        host: &mut Host<'_>,
        key: Option<&str>,
        event: &str,
        params: &[(String, ParamValue)],
        bind: &Bind<'_>,
    ) -> Result<Reply, Error> {
        self.fire_from(host, key, event, params, bind, false)
    }

    /// Fire `event` with `params` as the host: [`Engine::fire`], which also
    /// takes the events that the machine marks with `source: host` (ENG-6).
    /// Call it only for the host's own events, such as the result of its
    /// checks, never for an event that the agent chose.
    // sokf-implements: ENG-6_AC-1
    pub fn fire_as_host(
        &self,
        host: &mut Host<'_>,
        key: Option<&str>,
        event: &str,
        params: &[(String, ParamValue)],
        bind: &Bind<'_>,
    ) -> Result<Reply, Error> {
        self.fire_from(host, key, event, params, bind, true)
    }

    fn fire_from(
        &self,
        host: &mut Host<'_>,
        key: Option<&str>,
        event: &str,
        params: &[(String, ParamValue)],
        bind: &Bind<'_>,
        as_host: bool,
    ) -> Result<Reply, Error> {
        let session = match key {
            Some(k) => self.session(host, k)?,
            // Saved only if the enter succeeds: a rejected keyless call
            // leaves nothing behind (AGT-3).
            None if event == "enter" => self.new_session(host, bind)?,
            None => return Err(Error::MissingSession),
        };
        let mut turn = Turn::new(&self.config, host, session, event);
        turn.unsaved = key.is_none();
        turn.as_host = as_host;
        turn.under_harness = self.under_harness;
        turn.session.last_active = turn.now;
        // Saved with the session by every path that records the event.
        turn.session.blocked = false;
        turn.session.released = false;
        audit::begin(&mut turn);
        let reply = if turn.session.holding.is_some() {
            machine::fire(&mut turn, params)?
        } else {
            idle::fire(&mut turn, params)?
        };
        // A rejected keyless call saved no session, so it has no audit to add
        // to.
        if !(turn.unsaved && !reply.ok) {
            let ask = Ask {
                source: if as_host { "host" } else { "agent" },
                call: "fire",
                event: Some(event),
                params,
                created: turn.unsaved,
            };
            let outcome = audit::outcome(reply.ok);
            audit::record(&mut turn, &ask, outcome, &reply.location, &reply.text)?;
        }
        Ok(reply)
    }

    /// Decide the stop hook (AGT-8..6): in a machine state, block with the
    /// list of events unless the agent yielded. A session in idle, or an
    /// unknown session, can stop.
    // sokf-implements: AGT-8_AC-1
    // sokf-implements: AGT-8_AC-2
    // sokf-implements: AGT-8_AC-3
    // sokf-implements: AGT-8_AC-5
    pub fn stop(
        &self,
        host: &mut Host<'_>,
        key: &str,
        stop_hook_active: bool,
    ) -> Result<Stop, Error> {
        self.stop_from(host, key, stop_hook_active, false)
    }

    /// Decide a sub-agent's hand-back of its report (`AGT-8`) as
    /// [`Engine::stop`] decides the stop of an agent that is already
    /// continuing, because the hand-back ends the sub-agent's turn. A
    /// hand-back let through as a runaway releases the sub-agent, whose later
    /// stops then go through until it fires an event or a prompt arrives.
    // sokf-implements: AGT-8_AC-5
    pub fn hand_back(&self, host: &mut Host<'_>, key: &str) -> Result<Stop, Error> {
        self.stop_from(host, key, true, true)
    }

    fn stop_from(
        &self,
        host: &mut Host<'_>,
        key: &str,
        stop_hook_active: bool,
        hand_back: bool,
    ) -> Result<Stop, Error> {
        let Some(session) = host.store.session(key)? else {
            return Ok(Stop::Allow);
        };
        let mut turn = Turn::new(&self.config, host, session, "");
        audit::begin(&mut turn);
        let (stop, at) = Self::decide(&mut turn, stop_hook_active, hand_back)?;
        let (outcome, text) = match &stop {
            Stop::Allow => ("allow", ""),
            Stop::Block(t) => ("block", t.as_str()),
            Stop::Runaway(t) => ("runaway", t.as_str()),
        };
        audit::record(&mut turn, &Ask::agent("stop"), outcome, &at, text)?;
        Ok(stop)
    }

    /// The stop decision for `turn`'s session, and where the session is.
    fn decide(
        turn: &mut Turn<'_, '_>,
        stop_hook_active: bool,
        hand_back: bool,
    ) -> Result<(Stop, Location), Error> {
        let allow = || Ok((Stop::Allow, Location::default()));
        // After a hand-back went through, the engine lets the sub-agent's
        // stops through until it fires an event or starts again. A stop that
        // is already continuing still goes through as a runaway, with the
        // events list (AGT-8_AC-3).
        if turn.session.may_stop() || (turn.session.released && !stop_hook_active) {
            return allow();
        }
        // The runaway release needs both the harness's flag and no event
        // fired since the last block: a fire clears `blocked`.
        let runaway = stop_hook_active && turn.session.blocked;
        // A moved instance is reported once, here, and the session drops to
        // idle (AGT-10). An unconfigured machine lets the agent stop.
        let reply = match machine::held(turn, true)? {
            Ok((m, inst)) => machine::view_held(turn, m, &inst, false),
            Err(machine::Gone::Moved(r)) => *r,
            Err(machine::Gone::Unconfigured(_)) => return allow(),
        };
        if runaway {
            if hand_back && !turn.session.released {
                turn.session.released = true;
                turn.host.store.put_session(&turn.session)?;
            }
            return Ok((Stop::Runaway(reply.text), reply.location));
        }
        if !turn.session.blocked {
            turn.session.blocked = true;
            turn.host.store.put_session(&turn.session)?;
        }
        Ok((Stop::Block(reply.text), reply.location))
    }

    /// Handle a user prompt: clear the flags yielded, blocked, and released,
    /// and inject nothing (`AGT-8`).
    // sokf-implements: AGT-8_AC-4
    pub fn prompt_submitted(&self, host: &mut Host<'_>, key: &str) -> Result<(), Error> {
        if let Some(mut s) = host.store.session(key)?
            && (s.yielded || s.blocked || s.released)
        {
            s.yielded = false;
            s.blocked = false;
            s.released = false;
            host.store.put_session(&s)?;
        }
        Ok(())
    }
}

/// `n` characters from [`ALPHABET`].
pub(crate) fn random_id(host: &mut Host<'_>, n: usize) -> String {
    let mut bits = host.ids.random();
    let mut out = String::with_capacity(n);
    for _ in 0..n {
        out.push(ALPHABET[(bits & 31) as usize] as char);
        bits >>= 5;
    }
    out
}
