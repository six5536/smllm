//! One audit entry for each call that drives a session, passed to a store
//! that keeps an audit (ENG-11).

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{prelude::*, utils::SmallMap};

/// An audit entry: what one call asked for and how the engine answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct AuditEntry {
    /// When the call was made, as Unix time in milliseconds.
    pub at: u64,
    /// The session key.
    pub session: String,
    /// Who made the call: `agent`, or `host` for `fire_as_host`.
    pub source: String,
    /// The call: `bind`, `view` (the tool with no event), `menu`, `fire`,
    /// or `stop`.
    pub call: String,
    /// The event given to a `fire`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub event: Option<String>,
    /// The machine of the instance that the call concerns.
    #[cfg_attr(feature = "serde", serde(default))]
    pub machine: Option<String>,
    /// That instance's id.
    #[cfg_attr(feature = "serde", serde(default))]
    pub instance: Option<String>,
    /// Its state before the call.
    #[cfg_attr(feature = "serde", serde(default))]
    pub from: Option<String>,
    /// The state where the session is after the call.
    #[cfg_attr(feature = "serde", serde(default))]
    pub to: Option<String>,
    /// The params as the call gave them, each as its text, which for a JSON
    /// value is its compact JSON. A repeated name keeps its last value.
    #[cfg_attr(feature = "serde", serde(default))]
    pub params: SmallMap<String>,
    /// The names of the events offered by the reply.
    #[cfg_attr(feature = "serde", serde(default))]
    pub offered: Vec<String>,
    /// `accepted` or `refused`, or for `stop`, `allow`, `block`, or
    /// `runaway`.
    pub outcome: String,
    /// Why the engine refused the call.
    #[cfg_attr(feature = "serde", serde(default))]
    pub reason: Option<String>,
    /// Notes, states passed through, guard results, and failed actions.
    #[cfg_attr(feature = "serde", serde(default))]
    pub trace: Vec<String>,
    /// The new session's binding, on the call that created the session.
    #[cfg_attr(feature = "serde", serde(default))]
    pub binding: Option<AuditBinding>,
}

/// How a new session is bound: what [`crate::Bind`] gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct AuditBinding {
    /// The harness, such as `claude` or `none`.
    pub harness: String,
    /// The harness's session id, when it has one.
    #[cfg_attr(feature = "serde", serde(default))]
    pub host_session: Option<String>,
    /// The working folder.
    pub cwd: String,
    /// The config files.
    #[cfg_attr(feature = "serde", serde(default))]
    pub configs: Vec<String>,
}
