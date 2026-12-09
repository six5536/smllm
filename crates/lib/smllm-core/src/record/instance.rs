//! An instance: one piece of work moving through a state machine (INST).

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{prelude::*, utils::SmallMap};

/// A machine id and an instance id, by which a session refers to an
/// instance.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct InstanceKey {
    /// The state machine's id.
    pub machine: String,
    /// The generated instance id.
    pub id: String,
}

/// An instance's status (AGT-10).
// sokf-implements: AGT-10_AC-2
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub enum Status {
    /// Held by a session.
    Active,
    /// Put aside by `unmatched`, until `resume` returns to it.
    Interrupted,
    /// Put aside by `pause`.
    Paused,
    /// Reached a final state, and kept (AGT-10).
    Completed,
}

impl Status {
    /// The name in lower case, as text and JSON write it.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Interrupted => "interrupted",
            Status::Paused => "paused",
            Status::Completed => "completed",
        }
    }
}

/// An instance record.
// sokf-implements: AGT-1_AC-4
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct Instance {
    /// The generated id, which never changes (AGT-10).
    pub id: String,
    /// The state machine's id.
    pub machine: String,
    /// The external ref, set once (AGT-10).
    #[cfg_attr(feature = "serde", serde(default, rename = "ref"))]
    pub r#ref: Option<String>,
    /// The current or saved state.
    pub state: String,
    /// The status.
    pub status: Status,
    /// The key of the session that holds the instance.
    #[cfg_attr(feature = "serde", serde(default))]
    pub holder: Option<String>,
    /// The version, incremented on every write (AGT-10).
    pub version: u64,
    /// The number of entries into each state (AGT-5).
    #[cfg_attr(feature = "serde", serde(default))]
    pub visits: SmallMap<u32>,
    /// The state that `unmatched` left for the fallback state (AGT-7).
    #[cfg_attr(feature = "serde", serde(default))]
    pub resume_state: Option<String>,
    /// The working directory, where the instance's commands run, as the host
    /// admitted it. An instance saved by an earlier release has none, and
    /// takes the holding session's folder at its next write (AGT-10).
    #[cfg_attr(feature = "serde", serde(default))]
    pub cwd: Option<String>,
    /// When the instance was created, as Unix time in milliseconds.
    pub created: u64,
    /// When the instance last changed, as Unix time in milliseconds.
    pub updated: u64,
}

impl Instance {
    /// The key by which sessions refer to the instance.
    pub fn key(&self) -> InstanceKey {
        InstanceKey {
            machine: self.machine.clone(),
            id: self.id.clone(),
        }
    }

    /// What the agent sees as the id param: the ref if it is set, otherwise
    /// the id (AGT-10).
    pub fn label(&self) -> &str {
        self.r#ref.as_deref().unwrap_or(&self.id)
    }

    /// Whether `session` holds the instance with `status`.
    pub fn held_by(&self, session: &str, status: Status) -> bool {
        self.status == status && self.holder.as_deref() == Some(session)
    }

    /// Where the instance's commands run: its working directory, or
    /// `session_cwd` for an instance without one (AGT-10).
    // sokf-implements: AGT-10_AC-9
    pub fn cwd<'a>(&'a self, session_cwd: &'a str) -> &'a str {
        self.cwd.as_deref().unwrap_or(session_cwd)
    }

    /// The number of entries into `state` so far.
    pub fn visits(&self, state: &str) -> u32 {
        self.visits.get(state).copied().unwrap_or(0)
    }
}
