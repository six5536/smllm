//! `smllm harness hook <HARNESS> <EVENT>`: one hook call for any harness
//! (HARN-3).

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::{
    Harness, harness,
    hook::{Answer, Event, HookInput, emit},
};
use smllm_core::{Bind, Stop, host::Store as _, record::Session};

use crate::{
    cli::HookArgs,
    error::Result,
    output::{self, EXIT_ERRORS},
    paths,
    runtime::{self, Runtime},
    store::FsStore,
};

/// The events smllm hooks into. The adapter installs the hook of an event
/// only for a harness that runs the event, so only Claude Code and Codex get
/// the hooks of a sub-agent. The hook before a tool runs only before the
/// tool [`HANDBACK`], which only Claude Code has.
// sokf-implements: HARN-1_AC-8
pub const EVENTS: [Event; 6] = [
    Event::SessionStart,
    Event::PromptSubmit,
    Event::Stop,
    Event::SubagentStart,
    Event::SubagentStop,
    Event::PreTool,
];

/// Claude Code's name for the tool with which a sub-agent hands back its
/// report and ends its turn.
pub const HANDBACK: &str = "SubagentHandback";

/// Whether `input` is the call of the tool [`HANDBACK`].
fn is_handback(input: &HookInput) -> bool {
    input.tool.as_ref().is_some_and(|t| t.name == HANDBACK)
}

/// The harness session ID of a sub-agent's binding, `subagent-AGENT_ID`
/// (`HARN-3_AC-7`), or none when the input's `agent_id` is missing or empty
/// (`HARN-3_AC-11`).
fn subagent_id(input: &HookInput) -> Option<String> {
    input
        .agent_id
        .as_deref()
        .filter(|a| !a.is_empty())
        .map(|a| format!("subagent-{a}"))
}

/// The hook command every harness runs.
pub const COMMAND: &str = "smllm harness hook {harness} {event}";

/// An event by its name, or by its name in smllm 0.2, so that hooks
/// installed by smllm 0.2 keep working until they are reinstalled.
// sokf-implements: HARN-3_AC-4
pub fn event(name: &str) -> Option<Event> {
    match name {
        "user-prompt-submit" => Some(Event::PromptSubmit),
        other => other.parse().ok(),
    }
}

/// The session key bound to a harness's session id.
pub(crate) fn bound_key(harness: &str, session_id: Option<&str>) -> Result<Option<String>> {
    let Some(sid) = session_id else {
        return Ok(None);
    };
    Ok(FsStore::user()?.binding(harness, sid)?)
}

/// Whether `h` can give `answer` at `event`.
fn can(h: &dyn Harness, event: Event, answer: &Answer) -> bool {
    h.answer(event, answer).is_ok()
}

/// The answer to one hook call, with `input` from the harness `h`. Each
/// harness keeps its own bindings, and a binding belongs to the harness that
/// sent the input: Cursor, when it runs Claude Code's hooks, binds as
/// `cursor`. Only an answer that shows a view loads the session's configs.
/// A prompt reads only the session, and a stop that the session allows
/// needs nothing more (`HARN-4`). The hooks of a sub-agent find the
/// sub-agent's session by the binding `subagent-AGENT_ID`. `explicit` is
/// `--config`. Only the start of an unbound session reads it, and the start
/// of an unbound sub-agent reads it only when the parent has no session.
// sokf-implements: HARN-3_AC-5
// sokf-implements: HARN-3_AC-6
// sokf-implements: HARN-3_AC-2
pub fn answer(
    h: &dyn Harness,
    event: Event,
    input: &HookInput,
    explicit: Option<&Path>,
) -> Result<Answer> {
    let allow = Answer::Allow { stderr: None };
    let harness = if input.harness.is_empty() {
        h.id()
    } else {
        input.harness.as_str()
    };
    // The input of a sub-agent's hook contains the parent's `session_id`, so
    // a sub-agent's session is bound to the sub-agent's `agent_id` instead.
    let sid = match event {
        // Before any tool but the hand-back, the hook gives the empty answer.
        // sokf-implements: HARN-3_AC-17
        Event::PreTool if !is_handback(input) => return Ok(allow),
        Event::SubagentStart | Event::SubagentStop | Event::PreTool => {
            // sokf-implements: HARN-3_AC-11
            // sokf-implements: HARN-3_AC-14
            let Some(id) = subagent_id(input) else {
                return Ok(allow);
            };
            Some(id)
        }
        _ => input.session_id.clone(),
    };
    let key = bound_key(harness, sid.as_deref())?;
    let session = match &key {
        Some(k) => FsStore::user()?.session(k),
        None => Ok(None),
    };
    match event {
        // The harness can't give the entry block to the agent at these
        // events, so bind nothing yet (HARN-3_AC-3).
        Event::SessionStart | Event::SubagentStart if !can(h, event, &context()) => Ok(allow),
        Event::SessionStart => start(harness, input, session.ok().flatten(), explicit),
        Event::SubagentStart => {
            let sid = sid.unwrap_or_default();
            subagent_start(harness, input, &sid, session.ok().flatten(), explicit)
        }
        Event::PromptSubmit => {
            if let Some(s) = session? {
                Runtime::new(&[])?.with_session(&s.key, |e, h| e.prompt_submitted(h, &s.key))??;
            }
            Ok(allow)
        }
        // sokf-implements: HARN-3_AC-10
        // sokf-implements: HARN-3_AC-15
        // sokf-implements: HARN-3_AC-16
        Event::Stop | Event::SubagentStop | Event::PreTool => {
            let Some(s) = session? else {
                return Ok(allow);
            };
            // The hook passes a hand-back to the engine's `hand_back`, which
            // treats the agent as already continuing, because the sub-agent
            // hands back its report to finish, and the hand-back's input has
            // no `stop_hook_active`. Whether the session blocked a stop or
            // denied a hand-back since the last event or the sub-agent's last
            // start then alone decides whether the hand-back goes through
            // (`HARN-3_AC-16`).
            let handback = event == Event::PreTool;
            // The hook reads the session again under the session's lock, so
            // that a running call of the smllm tool, such as a `yield` or an
            // event fired from idle, ends before the hook decides
            // (STORE-4_AC-2).
            runtime::with_session_lock(&s.key, || stop(&s.key, input.continuing, handback))?
        }
        // smllm installs no other hook, so it has nothing to answer.
        _ => Ok(allow),
    }
}

/// The answer at a stop or a hand-back of session `key`. A session that can
/// stop needs no config (`HARN-4`). Otherwise the engine decides a stop,
/// with `continuing` as the harness's flag that the agent is already
/// continuing, or a hand-back, whose block is a denial.
fn stop(key: &str, continuing: bool, handback: bool) -> Result<Answer> {
    let session = FsStore::user()?.session(key)?;
    let Some(s) = session.filter(|s| !s.may_stop()) else {
        return Ok(Answer::Allow { stderr: None });
    };
    let mut rt = Runtime::bound(Some(&s))?;
    let stop = rt.with(|e, h| {
        if handback {
            e.hand_back(h, key)
        } else {
            e.stop(h, key, continuing)
        }
    })?;
    Ok(match stop {
        Stop::Allow => Answer::Allow { stderr: None },
        Stop::Block(reason) if handback => Answer::Deny { reason },
        Stop::Block(reason) => Answer::Continue { reason },
        Stop::Runaway(text) => Answer::Allow { stderr: Some(text) },
    })
}

/// An empty context answer, to ask a harness whether it accepts context.
fn context() -> Answer {
    Answer::Context {
        text: String::new(),
    }
}

/// The entry block for a session start: the view of the bound `session`,
/// else a new binding from the explicit config, else from the configs
/// found at the input's `cwd`. Without a config, the answer allows the
/// start (HARN-3).
fn start(
    harness: &str,
    input: &HookInput,
    session: Option<Session>,
    explicit: Option<&Path>,
) -> Result<Answer> {
    // The bind of a bound session gives its view, and the session's audit
    // records the bind (ENG-11).
    if let Some(s) = &session {
        let mut rt = Runtime::bound(Some(s))?;
        let reply = rt.bind(Some(&s.key), harness, input.session_id.as_deref(), &s.cwd)?;
        return Ok(Answer::Context { text: reply.text });
    }
    let cwd = match &input.cwd {
        Some(c) => PathBuf::from(c),
        None => paths::cwd()?,
    };
    // sokf-implements: CLI-4_AC-1
    let files = paths::lookup(explicit, &cwd)?;
    if files.is_empty() {
        return Ok(Answer::Allow { stderr: None });
    }
    let mut rt = Runtime::new(&files)?;
    let reply = rt.bind(
        None,
        harness,
        input.session_id.as_deref(),
        &smllm_format::system_path_text(&cwd),
    )?;
    Ok(Answer::Context { text: reply.text })
}

/// The entry block for a sub-agent's start, bound to the harness session ID
/// `sid`. For a bound session, the hook gives the session's view, and clears
/// its yield because the harness also starts a sub-agent when it resumes one
/// (`HARN-3_AC-9`, `HARN-3_AC-13`). Otherwise, the hook binds a new session
/// with the input's `cwd` as its folder (`HARN-3_AC-7`, `HARN-3_AC-8`). The
/// new session takes the configs of the parent's session, bound to the
/// input's `session_id`, or else the configs found as at a session start. A
/// parent's binding or session that can't be read counts as none. Without a
/// parent's session or a config, the answer allows the start.
fn subagent_start(
    harness: &str,
    input: &HookInput,
    sid: &str,
    session: Option<Session>,
    explicit: Option<&Path>,
) -> Result<Answer> {
    // sokf-implements: HARN-3_AC-9
    // sokf-implements: HARN-3_AC-13
    if let Some(s) = &session {
        let mut rt = Runtime::bound(Some(s))?;
        let configs = rt.configs.clone();
        let bind = Bind {
            harness,
            host_session: Some(sid),
            cwd: &s.cwd,
            configs: &configs,
        };
        // One lock for both calls, so that no other call of the session runs
        // between them (STORE-4_AC-2).
        let reply = rt.with_session(&s.key, |e, h| {
            e.prompt_submitted(h, &s.key)?;
            e.bind(h, &bind)
        })??;
        return Ok(Answer::Context { text: reply.text });
    }
    let cwd = match &input.cwd {
        Some(c) => PathBuf::from(c),
        None => paths::cwd()?,
    };
    let parent = bound_key(harness, input.session_id.as_deref())
        .ok()
        .flatten()
        .and_then(|k| FsStore::user().ok()?.session(&k).ok().flatten());
    let mut rt = match &parent {
        // sokf-implements: HARN-3_AC-7
        Some(p) => Runtime::bound(Some(p))?,
        // sokf-implements: HARN-3_AC-8
        None => {
            let files = paths::lookup(explicit, &cwd)?;
            if files.is_empty() {
                return Ok(Answer::Allow { stderr: None });
            }
            Runtime::new(&files)?
        }
    };
    // sokf-implements: HARN-3_AC-12
    let reply = rt.bind(
        None,
        harness,
        Some(sid),
        &smllm_format::system_path_text(&cwd),
    )?;
    Ok(Answer::Context { text: reply.text })
}

/// `answer` in a form that `h` can give at `event`. A stop that `h` can't
/// block, or a tool call that it can't deny, goes on, with the events list
/// on stderr. Context that `h` can't add is dropped.
// sokf-implements: HARN-3_AC-3
pub fn degrade(h: &dyn Harness, event: Event, answer: Answer) -> Answer {
    if can(h, event, &answer) {
        return answer;
    }
    match answer {
        Answer::Continue { reason } | Answer::Deny { reason } => Answer::Allow {
            stderr: Some(reason),
        },
        Answer::Allow { .. } => answer,
        _ => Answer::Allow { stderr: None },
    }
}

/// `smllm harness hook <HARNESS> <EVENT>`.
// sokf-implements: HARN-3_AC-1
// sokf-implements: PLUG-1_AC-1
// sokf-implements: PLUG-1_AC-2
// sokf-implements: PLUG-1_AC-3
pub fn hook(args: &HookArgs, explicit: Option<&Path>) -> Result<u8> {
    // A failed hook exits with code 1 and writes only to stderr (HARN-3).
    let Some(h) = harness::find(&args.name) else {
        eprintln!("error: no harness named {}", args.name);
        return Ok(EXIT_ERRORS);
    };
    let Some(event) = event(&args.hook) else {
        let names: Vec<&str> = EVENTS.iter().map(|e| e.as_str()).collect();
        eprintln!(
            "error: no hook event named {} (events answered by smllm: {})",
            args.hook,
            names.join(", ")
        );
        return Ok(EXIT_ERRORS);
    };
    let mut stdin = String::new();
    let _ = std::io::stdin().read_to_string(&mut stdin);
    // Input that doesn't parse counts as empty, because no field is required
    // (HARN-3).
    let input = HookInput::parse(h.as_ref(), event, &stdin).unwrap_or_default();
    let result = answer(h.as_ref(), event, &input, explicit).map(|a| degrade(h.as_ref(), event, a));
    emit(
        h.as_ref(),
        event,
        result,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
    .map_err(output::stdout_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: HARN-3_AC-4
    #[test]
    fn old_event_names_still_parse() {
        assert_eq!(event("user-prompt-submit"), Some(Event::PromptSubmit));
        assert_eq!(event("prompt-submit"), Some(Event::PromptSubmit));
        assert_eq!(event("session-start"), Some(Event::SessionStart));
        assert_eq!(event("stop"), Some(Event::Stop));
        assert_eq!(event("nope"), None);
    }

    // sokf-tests: HARN-3_AC-3
    #[test]
    fn answers_a_harness_cannot_give_degrade_to_allow() {
        let reason = || "<smllm>events</smllm>".to_string();
        for h in harness::builtin().iter().filter(|h| h.id() != "agents") {
            // Every harness with hooks can keep the agent working at a stop.
            assert_eq!(
                degrade(
                    h.as_ref(),
                    Event::Stop,
                    Answer::Continue { reason: reason() }
                ),
                Answer::Continue { reason: reason() },
                "{}",
                h.id()
            );
            let ctx = Answer::Context { text: "x".into() };
            let got = degrade(h.as_ref(), Event::SessionStart, ctx.clone());
            assert!(got == ctx || got == Answer::Allow { stderr: None });
            assert!(can(h.as_ref(), Event::SessionStart, &got), "{}", h.id());
        }
        let copilot = harness::find("copilot").unwrap();
        assert_eq!(
            degrade(
                copilot.as_ref(),
                Event::SessionStart,
                Answer::Context { text: "x".into() }
            ),
            Answer::Allow { stderr: None }
        );
        let agents = harness::find("agents").unwrap();
        assert_eq!(
            degrade(
                agents.as_ref(),
                Event::Stop,
                Answer::Continue { reason: reason() }
            ),
            Answer::Allow {
                stderr: Some(reason())
            }
        );
        // A denial that the harness can't give keeps its reason on stderr.
        assert_eq!(
            degrade(
                agents.as_ref(),
                Event::PreTool,
                Answer::Deny { reason: reason() }
            ),
            Answer::Allow {
                stderr: Some(reason())
            }
        );
    }
}
