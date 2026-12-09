//! Guards and actions, in the XState form `{type, params}` (FMT-3).

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{prelude::*, utils::SmallMap};

/// The value of a param of a guard or an action, as written in the machine
/// file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(untagged))]
pub enum Value {
    /// A string, such as `run: "cargo test"` or `cwd: ...`.
    Str(String),
    /// An integer, such as `timeoutSecs: 300`.
    Int(i64),
    /// A boolean.
    Bool(bool),
    /// A list of strings, such as `run: [cargo, test]`, which runs the
    /// program without a shell.
    List(Vec<String>),
}

impl Value {
    /// The string, if this is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The integer, if this is one.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }
}

/// A guard on a transition.
// sokf-implements: AGT-6_AC-1
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub enum GuardDef {
    /// `visits`: true when `state` has been entered at least `at_least`
    /// times, counting the current entry. The core evaluates it.
    Visits {
        /// The state whose entries are counted.
        state: String,
        /// The threshold.
        at_least: u32,
    },
    /// A kind that the host evaluates, such as `command`.
    Host {
        /// The guard `type`.
        kind: String,
        /// Its `params`.
        params: SmallMap<Value>,
    },
}

/// Prompt text, inline or from a file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub enum Prompt {
    /// Inline text.
    Text(String),
    /// A file, read through the host's `InstructionSource` at request time.
    File(String),
    /// A file read only if it exists: the implied `enter-<STATE>.md`.
    DefaultFile(String),
}

/// An action in `entry`, `exit`, or a transition's `actions`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(Serialize, Deserialize),
    serde(rename_all = "camelCase")
)]
pub enum ActionDef {
    /// Text for the agent, gathered into `<instructions>` (AGT-6).
    Prompt(Prompt),
    /// Set the instance's ref from the event's ref param (AGT-10).
    SetRef,
    /// A kind that the host runs, such as `command`.
    Host {
        /// The action `type`.
        kind: String,
        /// Its `params`.
        params: SmallMap<Value>,
    },
}
