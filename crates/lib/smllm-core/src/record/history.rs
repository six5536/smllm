//! One history line for each event, appended by the store as JSON Lines
//! (AGT-1).

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{prelude::*, utils::SmallMap};

/// A history entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub struct HistoryEntry {
    /// When the event was fired, as Unix time in milliseconds.
    pub at: u64,
    /// The session key.
    pub session: String,
    /// The event fired, such as `enter` or `submit`.
    pub event: String,
    /// The state before the event.
    #[cfg_attr(feature = "serde", serde(default))]
    pub from: Option<String>,
    /// The state after the event.
    #[cfg_attr(feature = "serde", serde(default))]
    pub to: Option<String>,
    /// The event's params (AGT-1: kept here, not on the instance).
    #[cfg_attr(feature = "serde", serde(default))]
    pub params: SmallMap<String>,
    /// Notes, states passed through, guard results, and failed actions.
    #[cfg_attr(feature = "serde", serde(default))]
    pub trace: Vec<String>,
}
