//! A session: one harness conversation, keyed by an smllm session key.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{prelude::*, record::InstanceKey};

/// A session record (STORE-1, STORE-2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct Session {
    /// The session key, such as `sm-k7f3q2`.
    pub key: String,
    /// The harness that bound the session, such as `claude` or `none`.
    pub harness: String,
    /// The harness's session id, when it has one.
    #[cfg_attr(feature = "serde", serde(default))]
    pub host_session: Option<String>,
    /// The working directory when the session was bound, where the commands
    /// of guards and actions run (CLI-11).
    pub cwd: String,
    /// The config files bound when the session was created (STORE-2). The
    /// core doesn't interpret them.
    #[cfg_attr(feature = "serde", serde(default))]
    pub configs: Vec<String>,
    /// The instance that the session works on, or `None` in idle.
    #[cfg_attr(feature = "serde", serde(default))]
    // sokf-implements: AGT-10_AC-1
    pub holding: Option<InstanceKey>,
    /// The instance put aside by `unmatched` (IDLE: detour).
    #[cfg_attr(feature = "serde", serde(default))]
    pub interrupted: Option<InstanceKey>,
    /// True when the agent fired `yield` since the last user prompt (AGT-8).
    #[cfg_attr(feature = "serde", serde(default))]
    pub yielded: bool,
    /// True when the stop hook blocked, and the agent has fired no event
    /// since (AGT-8). Only then does a harness continuation let the agent
    /// stop.
    #[cfg_attr(feature = "serde", serde(default))]
    pub blocked: bool,
    /// True when the engine let a sub-agent's hand-back through as a runaway,
    /// and the agent has fired no event and no prompt has arrived since
    /// (`AGT-8`). The engine then lets a stop without a continuation through,
    /// such as the sub-agent's stop that follows the hand-back, and lets a
    /// stop with a continuation through as a runaway.
    #[cfg_attr(feature = "serde", serde(default))]
    pub released: bool,
    /// When the session was created, as Unix time in milliseconds.
    pub created: u64,
    /// The time of the last call, as Unix time in milliseconds.
    pub last_active: u64,
}

impl Session {
    /// Whether the stop hook lets the agent stop immediately: the agent
    /// yielded, or the session holds no instance (`AGT-8`). The stop decision
    /// also reads `released`, whose effect depends on the harness's flag that
    /// the agent is already continuing.
    pub fn may_stop(&self) -> bool {
        self.yielded || self.holding.is_none()
    }
}
