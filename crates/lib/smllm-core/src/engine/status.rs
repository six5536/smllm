//! Where a session is, as data, for status lines (ENG-3).

#[cfg(feature = "serde")]
use serde::Serialize;

use crate::{
    engine::{Engine, Error, machine::owned},
    host::Host,
    model::Machine,
    prelude::*,
    record::{Instance, Status},
};

/// A session's status: the `smllm statusline --json` object (ENG-3).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize), serde(rename_all = "camelCase"))]
pub struct SessionStatus {
    /// The session key.
    pub session: String,
    /// True when the session holds no instance.
    pub idle: bool,
    /// The held instance's state machine.
    pub machine: Option<String>,
    /// Its current state.
    pub state: Option<String>,
    /// The number of entries into that state so far.
    pub visit: Option<u32>,
    /// True when the agent fired `yield` since the last user prompt.
    pub yielded: bool,
    /// The held instance.
    pub instance: Option<InstanceStatus>,
    /// The instance put aside by `unmatched`.
    pub interrupted: Option<InstanceStatus>,
    /// The number of paused instances of the configured state machines.
    pub paused: u32,
}

/// An instance, as a status shows it (ENG-3_AC-3).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize), serde(rename_all = "camelCase"))]
pub struct InstanceStatus {
    /// The state machine's id.
    pub machine: String,
    /// What the machine calls an instance, such as `issue`.
    pub kind: String,
    /// The generated id.
    pub id: String,
    /// The external ref, after it is set.
    #[cfg_attr(feature = "serde", serde(rename = "ref"))]
    pub r#ref: Option<String>,
    /// The ref if it is set, otherwise the id.
    pub label: String,
    /// `active`, `interrupted`, `paused`, or `completed`.
    pub status: String,
}

impl InstanceStatus {
    fn new(machine: &Machine, inst: &Instance) -> Self {
        Self {
            machine: machine.id.clone(),
            kind: machine.instance.kind.clone(),
            id: inst.id.clone(),
            r#ref: inst.r#ref.clone(),
            label: inst.label().to_string(),
            status: inst.status.as_str().to_string(),
        }
    }
}

impl Engine {
    /// Where session `key` is. It only reads, and never binds, writes, or
    /// runs a command (STL-1). A held instance that moved, or whose machine
    /// isn't configured, shows as idle, as in the view.
    // sokf-implements: STL-1_AC-5
    // sokf-implements: ENG-3_AC-2
    // sokf-implements: ENG-3_AC-3
    // sokf-implements: ENG-3_AC-1
    pub fn status(&self, host: &mut Host<'_>, key: &str) -> Result<SessionStatus, Error> {
        let session = host
            .store
            .session(key)?
            .ok_or_else(|| Error::UnknownSession(key.to_string()))?;
        let config = self.config();
        let mut read = |k, status| owned(config, host.store, k, status, key);
        let held = match &session.holding {
            Some(k) => read(k, Status::Active)?,
            None => None,
        };
        let interrupted = match &session.interrupted {
            Some(k) => read(k, Status::Interrupted)?.map(|(m, i)| InstanceStatus::new(m, &i)),
            None => None,
        };
        let mut paused = 0;
        for m in &config.machines {
            paused += host.store.count(&m.id, Status::Paused)? as u32;
        }
        Ok(SessionStatus {
            session: session.key,
            idle: held.is_none(),
            machine: held.as_ref().map(|(m, _)| m.id.clone()),
            state: held.as_ref().map(|(_, i)| i.state.clone()),
            visit: held.as_ref().map(|(_, i)| i.visits(&i.state)),
            yielded: session.yielded,
            instance: held.as_ref().map(|(m, i)| InstanceStatus::new(m, i)),
            interrupted,
            paused,
        })
    }
}
