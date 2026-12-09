//! Offered events and their params: what the menu shows and what a call is
//! checked against (AGT-2, IDLE).

use smllm_json::ToJson as _;

use crate::{
    host::Matcher,
    model::{Config, EventDef, Machine, ParamKind, ParamSpec, State},
    prelude::*,
    record::Instance,
    utils::{join, join_with},
};

/// The names of the built-in events (AGT-2). `listPaused` is offered only in
/// idle, when the idle list was cut short (AGT-9), and `changeDirectory` only
/// in a machine state (AGT-13).
pub const BUILTINS: [&str; 7] = [
    "enter",
    "resume",
    "pause",
    "unmatched",
    "yield",
    "listPaused",
    "changeDirectory",
];

/// An offered event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The event's name.
    pub name: String,
    /// The guidance.
    pub description: Option<String>,
    /// The params.
    pub params: Vec<ParamView>,
}

/// A param as shown and checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParamView {
    /// The name.
    pub name: String,
    /// Whether the param is required.
    pub required: bool,
    /// The allowed values.
    pub enum_values: Vec<String>,
    /// The pattern.
    pub pattern: Option<String>,
    /// The guidance: the state's prompt for the param, or else the param's
    /// description.
    pub description: Option<String>,
    /// A string, or a JSON value (FMT-10).
    pub kind: ParamKind,
    /// A JSON param's bundled JSON Schema, as compact JSON text.
    pub schema: Option<String>,
}

impl ParamView {
    fn from_spec(spec: &ParamSpec, prompt: Option<&String>) -> Self {
        Self {
            name: spec.name.clone(),
            required: spec.required,
            enum_values: spec.enum_values.clone(),
            pattern: spec.pattern.clone(),
            description: prompt.cloned().or_else(|| spec.description.clone()),
            kind: spec.kind,
            schema: spec.schema.clone(),
        }
    }
}

/// A param's value as a host received it (AGT-3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamValue {
    /// A JSON string, such as a tool call sends. A JSON param takes it as
    /// that string, and never reads the JSON that it might contain.
    Str(String),
    /// Any other JSON value, as its JSON text. Only a JSON param accepts one.
    Json(String),
    /// Text with no JSON type, such as the `VALUE` of `smllm fire`'s
    /// `KEY=VALUE`. A string param takes it as it is, and a JSON param reads
    /// it as JSON text.
    Text(String),
}

impl From<&str> for ParamValue {
    fn from(s: &str) -> Self {
        ParamValue::Str(s.to_string())
    }
}

impl From<String> for ParamValue {
    fn from(s: String) -> Self {
        ParamValue::Str(s)
    }
}

/// The params of an event whose params are all strings, such as idle's
/// `enter`: a JSON value that isn't a string is an error that gives the
/// param's name.
// sokf-implements: AGT-3_AC-8
pub(crate) fn text_params(
    event: &str,
    given: &[(String, ParamValue)],
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (name, value) in given {
        match value {
            ParamValue::Str(s) | ParamValue::Text(s) => out.push((name.clone(), s.clone())),
            ParamValue::Json(_) => return Err(not_a_string(event, name)),
        }
    }
    Ok(out)
}

fn not_a_string(event: &str, name: &str) -> String {
    format!("{event} param {name} must be a string")
}

/// The guidance for a built-in event: the machine's override, otherwise
/// `default` (AGT-2).
// sokf-implements: AGT-2_AC-3
fn builtin_description(machine: Option<&Machine>, name: &str, default: String) -> Option<String> {
    machine
        .and_then(|m| m.events.get(name))
        .and_then(|e| e.description.clone())
        .or(Some(default))
}

/// The events offered in a machine state: its `on` events, then the
/// built-in events (AGT-2). `state` is `None` when the saved state no
/// longer exists (AGT-11).
// sokf-implements: AGT-2_AC-1
// sokf-implements: AGT-10_AC-8
pub(crate) fn machine_offers(
    machine: &Machine,
    state: Option<&State>,
    inst: &Instance,
) -> Vec<Offer> {
    let mut offers = Vec::new();
    if let Some(state) = state {
        if state.is_final {
            return offers;
        }
        let empty = EventDef::default();
        for on in &state.on {
            let def = machine.events.get(&on.event).unwrap_or(&empty);
            let prompts = state.param_descriptions.get(&on.event);
            offers.push(Offer {
                name: on.event.clone(),
                description: on
                    .description()
                    .map(ToString::to_string)
                    .or_else(|| def.description.clone()),
                params: def
                    .params
                    .iter()
                    .map(|p| ParamView::from_spec(p, prompts.and_then(|m| m.get(&p.name))))
                    .collect(),
            });
        }
    }
    let subject = format!("{} {}", machine.instance.kind, inst.label());
    // The fallback state as the engine finds it (`unmatched` in machine.rs).
    let in_fallback = state.is_some_and(|s| machine.fallback().is_some_and(|f| f.name == s.name));
    offers.extend(builtin_offers(
        machine,
        &BuiltinsAt {
            here: state.map(|s| s.name.as_str()),
            in_fallback,
            subject: &subject,
            back: inst.resume_state.as_deref().filter(|_| in_fallback),
        },
    ));
    offers
}

/// Where the built-in events of a machine state are offered, in the words
/// that their guidance uses (AGT-2).
#[derive(Debug, Clone, Copy)]
pub struct BuiltinsAt<'a> {
    /// The state, for the guidance of `yield`, or `None` when the saved state
    /// no longer exists, in which case `yield` isn't offered.
    pub here: Option<&'a str>,
    /// Whether the state is the fallback state, where `unmatched` returns to
    /// idle.
    pub in_fallback: bool,
    /// The instance, for the guidance of `pause`, such as `bug BUG-7`.
    pub subject: &'a str,
    /// The state that `resume` returns to, or `None`, in which case `resume`
    /// isn't offered.
    pub back: Option<&'a str>,
}

/// The built-in events of a machine state that isn't final, in the order
/// that the agent sees them: `resume`, `yield`, `pause`, `unmatched`, and
/// `changeDirectory`, each with the machine's guidance or the default
/// (AGT-2).
// sokf-implements: AGT-13_AC-1
pub fn builtin_offers(machine: &Machine, b: &BuiltinsAt<'_>) -> Vec<Offer> {
    let mut offers = Vec::new();
    if let Some(back) = b.back {
        offers.push(Offer {
            name: "resume".to_string(),
            description: builtin_description(Some(machine), "resume", format!("Return to {back}.")),
            params: Vec::new(),
        });
    }
    if let Some(here) = b.here {
        offers.push(Offer {
            name: "yield".to_string(),
            description: builtin_description(
                Some(machine),
                "yield",
                format!("Stop for now and stay in {here}."),
            ),
            params: vec![ParamView {
                name: "note".to_string(),
                description: Some("What you are waiting for.".to_string()),
                ..ParamView::default()
            }],
        });
    }
    offers.push(Offer {
        name: "pause".to_string(),
        description: builtin_description(
            Some(machine),
            "pause",
            format!("Put {} aside and return to idle.", b.subject),
        ),
        params: Vec::new(),
    });
    let detour = match machine.fallback() {
        Some(f) if !b.in_fallback => {
            format!(
                "The request fits none of these; handle it in {}, then resume.",
                f.name
            )
        }
        _ => "The request fits none of these; handle it from idle, then resume.".to_string(),
    };
    offers.push(Offer {
        name: "unmatched".to_string(),
        description: builtin_description(Some(machine), "unmatched", detour),
        params: Vec::new(),
    });
    offers.push(Offer {
        name: "changeDirectory".to_string(),
        description: builtin_description(
            Some(machine),
            "changeDirectory",
            format!("Move the working directory of {}.", b.subject),
        ),
        params: vec![ParamView {
            name: "cwd".to_string(),
            required: true,
            description: Some(
                "The new directory: absolute, or relative to the current one.".to_string(),
            ),
            ..ParamView::default()
        }],
    });
    offers
}

/// Whether an agent sees and fires `event` of `machine`: every event but one
/// that `meta.events` marks with `source: host`. Every path that shows an
/// agent its events, or takes an event from it, calls this function (AGT-2,
/// AGT-3).
pub(crate) fn for_agent(machine: &Machine, event: &str) -> bool {
    !machine.host_only(event)
}

/// [`machine_offers`] as an agent sees them: without the host-only events
/// (AGT-2).
// sokf-implements: AGT-2_AC-4
pub(crate) fn agent_offers(
    machine: &Machine,
    state: Option<&State>,
    inst: &Instance,
) -> Vec<Offer> {
    let mut offers = machine_offers(machine, state, inst);
    offers.retain(|o| for_agent(machine, &o.name));
    offers
}

// sokf-implements: ENG-6_AC-3
/// Whether the agent can start `machine`. Under a harness, the agent can't
/// start a machine that only a host can drive, and the engine refuses its
/// `enter` (ENG-6).
pub(crate) fn startable(machine: &Machine, under_harness: bool) -> bool {
    !under_harness || !machine.events.iter().any(|(_, e)| e.host_only)
}

/// The events offered in idle: `enter`, `resume` when an instance is
/// interrupted, and `listPaused` when `paused` gives the number of paused
/// instances, because the idle list left some of them out (AGT-9).
// sokf-implements: AGT-10_AC-8
pub(crate) fn idle_offers(
    config: &Config,
    under_harness: bool,
    interrupted: Option<(&Machine, &Instance)>,
    paused: Option<usize>,
) -> Vec<Offer> {
    let startable: Vec<&Machine> = config
        .machines
        .iter()
        .filter(|m| startable(m, under_harness))
        .collect();
    let mut ref_params: Vec<&str> = Vec::new();
    for m in &startable {
        if !ref_params.contains(&m.instance.ref_param.as_str()) {
            ref_params.push(&m.instance.ref_param);
        }
    }
    let mut offers = vec![Offer {
        name: "enter".to_string(),
        description: Some("Start a new instance of a state machine, or continue one.".to_string()),
        params: vec![
            ParamView {
                name: "stateMachine".to_string(),
                required: true,
                enum_values: startable.iter().map(|m| m.id.clone()).collect(),
                description: Some("The state machine to enter.".to_string()),
                ..ParamView::default()
            },
            ParamView {
                name: join_with(&mut ref_params.iter().copied(), " | "),
                description: Some(
                    "The id param that the list of state machines names for the machine: an \
                     existing id or ref continues that instance, and a new ref starts one with \
                     it. Omit it to start a new instance."
                        .to_string(),
                ),
                ..ParamView::default()
            },
            ParamView {
                name: "state".to_string(),
                description: Some(
                    "An entry point to enter instead, or any state for an instance whose saved \
                     state no longer exists. Omit it to enter a new instance at the initial \
                     state, or an existing one at its saved state."
                        .to_string(),
                ),
                ..ParamView::default()
            },
            ParamView {
                name: "cwd".to_string(),
                description: Some(
                    "The instance's working directory: absolute, or relative to the session's \
                     folder. Omit it to start a new instance in the session's folder, or to keep \
                     an existing one's directory."
                        .to_string(),
                ),
                ..ParamView::default()
            },
        ],
    }];
    if ref_params.is_empty() {
        // With no machines, there is no id param to offer.
        offers[0].params.remove(1);
    }
    if let Some((m, inst)) = interrupted {
        offers.push(Offer {
            name: "resume".to_string(),
            description: builtin_description(
                Some(m),
                "resume",
                format!(
                    "Return to {} {} ({}) at {}.",
                    m.instance.kind,
                    inst.label(),
                    m.id,
                    inst.state
                ),
            ),
            params: Vec::new(),
        });
    }
    if let Some(n) = paused {
        offers.push(Offer {
            name: "listPaused".to_string(),
            description: Some(format!(
                "List all {n} paused instances, most recently updated first."
            )),
            params: Vec::new(),
        });
    }
    offers
}

/// Check `given` against an offer's params (MCP-1, AGT-3). Returns the
/// params in declaration order, or the error message.
// sokf-implements: AGT-3_AC-3
pub(crate) fn check_params(
    offer: &Offer,
    given: &[(String, ParamValue)],
    matcher: &dyn Matcher,
) -> Result<Vec<(String, String)>, String> {
    for (name, _) in given {
        if !offer.params.iter().any(|p| &p.name == name) {
            return Err(if offer.params.is_empty() {
                format!("{} takes no params, but got {name}", offer.name)
            } else {
                let names = join(offer.params.iter().map(|p| p.name.as_str()));
                format!("{} has no param {name} (params: {})", offer.name, names)
            });
        }
    }
    let mut out = Vec::new();
    for p in &offer.params {
        let Some((_, value)) = given.iter().find(|(n, _)| n == &p.name) else {
            if p.required {
                return Err(format!("{} needs param {}", offer.name, p.name));
            }
            continue;
        };
        let value = match (p.kind, value) {
            (ParamKind::String, ParamValue::Str(s) | ParamValue::Text(s)) => {
                check_value(&offer.name, p, s, matcher)?;
                s.clone()
            }
            // sokf-implements: AGT-3_AC-8
            (ParamKind::String, ParamValue::Json(_)) => {
                return Err(not_a_string(&offer.name, &p.name));
            }
            // A JSON string stays a string, so that the host can tell it from
            // an object written in its text.
            // sokf-implements: AGT-3_AC-9
            (ParamKind::Json, ParamValue::Str(s)) => smllm_json::to_string(s.as_str()),
            (ParamKind::Json, ParamValue::Json(s) | ParamValue::Text(s)) => {
                compact_json(&offer.name, &p.name, s)?
            }
        };
        if p.kind == ParamKind::Json {
            check_schema(&offer.name, p, &value, matcher)?;
        }
        out.push((p.name.clone(), value));
    }
    Ok(out)
}

// sokf-implements: AGT-3_AC-10
/// Check a JSON param's value against its schema through the host, which
/// returns one error for each part that fails, or nothing when it checks no
/// schema (AGT-3).
fn check_schema(
    event: &str,
    p: &ParamView,
    value: &str,
    matcher: &dyn Matcher,
) -> Result<(), String> {
    let Some(schema) = &p.schema else {
        return Ok(());
    };
    match matcher.check_json(schema, value) {
        // One sentence for each error, on the one line of the error: at
        // most `MAX_ERRORS`, each at most `MAX_ERROR` characters, because an
        // error can repeat the whole value.
        Some(errors) if errors.iter().any(|e| !e.trim().is_empty()) => {
            const MAX_ERRORS: usize = 10;
            const MAX_ERROR: usize = 200;
            let errors: Vec<&String> = errors.iter().filter(|e| !e.trim().is_empty()).collect();
            let mut msg = format!("{event} param {} doesn't match its schema", p.name);
            for e in errors.iter().take(MAX_ERRORS) {
                msg.push_str(". ");
                // The name smllm stays lowercase at the start of a sentence.
                let e = e.trim();
                let mut c = e.chars();
                if let Some(first) = c.next() {
                    if e.starts_with("smllm") {
                        msg.push(first);
                    } else {
                        msg.extend(first.to_uppercase());
                    }
                }
                let rest: String = c.by_ref().take(MAX_ERROR - 1).collect();
                msg.push_str(&rest);
                if c.next().is_some() {
                    msg.push('…');
                }
            }
            if errors.len() > MAX_ERRORS {
                msg.push_str(&format!(". And {} more", errors.len() - MAX_ERRORS));
            }
            Err(msg)
        }
        _ => Ok(()),
    }
}

/// A JSON param's value as compact JSON text, or an error that gives the
/// param's name (FMT-10). The host checks the value against the schema.
// sokf-implements: AGT-3_AC-6
// sokf-implements: AGT-3_AC-7
fn compact_json(event: &str, name: &str, text: &str) -> Result<String, String> {
    match smllm_json::parse(text) {
        Ok(v) => {
            let mut out = String::new();
            v.write_json(&mut out);
            Ok(out)
        }
        Err(e) => Err(format!("{event} param {name} must be a JSON value: {e}")),
    }
}

/// Check one value against `enum` and `pattern`.
pub(crate) fn check_value(
    event: &str,
    p: &ParamView,
    value: &str,
    matcher: &dyn Matcher,
) -> Result<(), String> {
    if !p.enum_values.is_empty() && !p.enum_values.iter().any(|v| v == value) {
        return Err(format!(
            "{event} param {} must be one of: {} (got \"{value}\")",
            p.name,
            join(p.enum_values.iter().map(String::as_str))
        ));
    }
    if let Some(pat) = &p.pattern {
        match matcher.is_match(pat, value) {
            Ok(true) => {}
            Ok(false) => {
                return Err(format!(
                    "{event} param {} must match {pat} (got \"{value}\")",
                    p.name
                ));
            }
            Err(e) => {
                return Err(format!(
                    "{event} param {}: invalid pattern {pat}: {e}",
                    p.name
                ));
            }
        }
    }
    Ok(())
}
