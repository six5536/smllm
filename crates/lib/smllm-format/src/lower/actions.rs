//! Lower `{type, params}` actions and guards (FMT-3, CLI-11..7).

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use smllm_core::{
    SmallMap,
    host::InstructionSource,
    model::{ActionDef, GuardDef, Prompt, Value},
};

use crate::{
    load::Mode,
    lower::checker::{Checker, YPath},
    source::{ActionSrc, Actions, CommandParams, GuardSrc, Run, StringOr},
};

/// The variable of a command's `cwd` that gives the machine file's folder
/// (CLI-11).
const MACHINE_DIR: &str = "${machineDir}";

/// The token at the start of a compiled command's `cwd` that represents the
/// folder of the file read by `smllm compile`. A JavaScript host replaces the
/// token with that folder (FMT-8).
const CONFIG_DIR: &str = "${configDir}";

/// Fences the agent text must not contain (AGT-1).
const FENCES: [&str; 3] = ["</smllm>", "</instructions>", "</events>"];

/// Where a machine's other files are, the source that reads them, and what
/// the load does with them.
pub(crate) struct Files<'a> {
    pub dir: &'a Path,
    pub mode: Mode,
    /// Reads every file of the machine (FMT-11).
    source: &'a dyn InstructionSource,
    /// Files that [`Mode::Run`] has already found, so that a file given by
    /// several states is checked once.
    found: RefCell<Vec<PathBuf>>,
    /// Every file the load read or checked besides the machine file, found
    /// or not: the result depends on them (a cached load is stale when one
    /// changes, MCP-1).
    probed: RefCell<Vec<PathBuf>>,
    /// In [`Mode::Inline`], the machine file's folder relative to the file
    /// read by `smllm compile`, as the config gives it (`""` when they are one
    /// folder). `compiled_cwd` writes it, `/`-separated, after
    /// `${configDir}` in a `cwd` that starts with `${machineDir}`.
    prefix: String,
}

impl<'a> Files<'a> {
    pub(crate) fn new(source: &'a dyn InstructionSource, dir: &'a Path, mode: Mode) -> Self {
        Self {
            dir,
            mode,
            source,
            found: RefCell::default(),
            probed: RefCell::default(),
            prefix: String::new(),
        }
    }

    /// Sets the prefix for [`Mode::Inline`]: the machine file's folder
    /// relative to the file read by `smllm compile`, as its config gives it.
    pub(crate) fn with_prefix(mut self, prefix: &str) -> Self {
        self.prefix = prefix.to_string();
        self
    }

    /// A compiled `cwd`: a leading `${machineDir}` becomes `${configDir}`
    /// and the segments of the prefix, joined with `/` on every OS and
    /// without `.` segments, so that the output has the same bytes on any
    /// computer. The rest of the path, and any other `cwd`, stays as written.
    // sokf-implements: FMT-8_AC-3
    // sokf-implements: FMT-8_AC-4
    fn compiled_cwd(&self, cwd: &str) -> String {
        let Some(rest) = cwd.strip_prefix(MACHINE_DIR) else {
            return cwd.to_string();
        };
        let prefix: Vec<&str> = self
            .prefix
            .split(['/', '\\'])
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if prefix.is_empty() {
            format!("{CONFIG_DIR}{rest}")
        } else {
            format!("{CONFIG_DIR}/{}{rest}", prefix.join("/"))
        }
    }

    /// The files this load read or checked besides the machine file.
    pub(crate) fn probed(self) -> Vec<PathBuf> {
        self.probed.into_inner()
    }

    fn probe(&self, path: &Path) {
        let mut probed = self.probed.borrow_mut();
        if !probed.iter().any(|p| p == path) {
            probed.push(path.to_path_buf());
        }
    }

    /// The text of the file at `full` through the machine's source, `None`
    /// when it doesn't exist.
    pub(crate) fn read(&self, full: &Path) -> Result<Option<String>, String> {
        self.probe(full);
        self.source.read(&crate::system_path_text(full))
    }

    /// The prompt file's text: `None` in [`Mode::Run`], which only checks
    /// that the file is there.
    fn prompt(&self, full: &Path) -> Result<Option<String>, String> {
        if self.mode == Mode::Run && self.found.borrow().iter().any(|p| p == full) {
            return Ok(None);
        }
        let text = self.read(full)?.ok_or_else(|| "no such file".to_string())?;
        if self.mode != Mode::Run {
            return Ok(Some(text));
        }
        self.found.borrow_mut().push(full.to_path_buf());
        Ok(None)
    }
}

/// Warn when author text contains smllm's fences (AGT-1).
// sokf-implements: FMT-3_AC-3
pub(crate) fn check_fences(c: &mut Checker<'_>, path: &YPath<'_>, text: &str) {
    for f in FENCES {
        if text.contains(f) {
            c.warning(
                path,
                format!("text contains `{f}`, which smllm uses to fence agent text"),
                Some("reword it so the agent can tell smllm's text from yours"),
                "AGT-1",
            );
        }
    }
}

/// Lower an action list. `set_ref_ok` is true only for the actions of a
/// transition under `on`.
// sokf-implements: FMT-3_AC-1
pub(crate) fn lower_actions(
    c: &mut Checker<'_>,
    files: &Files<'_>,
    path: &YPath<'_>,
    src: Option<&Actions>,
    set_ref_ok: bool,
) -> Vec<ActionDef> {
    let Some(src) = src else { return Vec::new() };
    let many = src.0.len() > 1;
    let mut out = Vec::new();
    for (i, a) in src.0.iter().enumerate() {
        let item = path.index(i);
        let p = if many { &item } else { path };
        let lowered = match a {
            StringOr::Str(s) if s == "setRef" => Some(ActionDef::SetRef),
            StringOr::Str(s) => {
                c.error(
                    p,
                    format!("unknown action `{s}`"),
                    Some("write an action as {type, params}. Only setRef can be a bare name"),
                    "FMT-3",
                );
                None
            }
            StringOr::Obj(ActionSrc::SetRef) => Some(ActionDef::SetRef),
            StringOr::Obj(ActionSrc::Prompt(pp)) => {
                lower_prompt(c, files, p, pp.text.as_deref(), pp.file.as_deref())
            }
            StringOr::Obj(ActionSrc::Command(cp)) => Some(ActionDef::Host {
                kind: "command".to_string(),
                params: lower_command(c, files, p, cp),
            }),
        };
        if matches!(lowered, Some(ActionDef::SetRef)) && !set_ref_ok {
            c.error(
                p,
                "setRef runs only in a transition's actions under `on`".to_string(),
                Some("entry, exit, and always have no event to read the ref param from"),
                "FMT-3",
            );
            continue;
        }
        out.extend(lowered);
    }
    out
}

/// Lower one prompt (`text` or `file`), and warn about smllm's fences. The
/// config's `[idle] on-enter` uses it too.
pub(crate) fn lower_prompt(
    c: &mut Checker<'_>,
    files: &Files<'_>,
    path: &YPath<'_>,
    text: Option<&str>,
    file: Option<&str>,
) -> Option<ActionDef> {
    match (text, file) {
        (Some(t), None) => {
            check_fences(c, path, t);
            Some(ActionDef::Prompt(Prompt::Text(t.to_string())))
        }
        (None, Some(f)) => {
            let full = files.dir.join(f);
            match files.prompt(&full) {
                Ok(text) => {
                    if let Some(t) = &text {
                        check_fences(c, path, t);
                    }
                    Some(ActionDef::Prompt(match text {
                        Some(t) if files.mode == Mode::Inline => Prompt::Text(t),
                        _ => Prompt::File(crate::system_path_text(&full)),
                    }))
                }
                Err(e) => {
                    c.error(
                        path,
                        format!("prompt file {f}: {e}"),
                        Some("the path is relative to the file that gives it"),
                        "FMT-3",
                    );
                    None
                }
            }
        }
        _ => {
            c.error(
                path,
                "a prompt needs exactly one of: text, file".to_string(),
                None,
                "FMT-3",
            );
            None
        }
    }
}

/// The implied `enter-<STATE>.md` prompt (FMT-3 default). In
/// [`Mode::Inline`], it is the file's text, or no prompt when the file
/// doesn't exist. In the other modes, it is a default file that the engine
/// reads when it shows the prompt.
pub(crate) fn default_prompt(
    c: &mut Checker<'_>,
    files: &Files<'_>,
    path: &YPath<'_>,
    state: &str,
) -> Option<ActionDef> {
    let full = files.dir.join(format!("enter-{state}.md"));
    match files.mode {
        // The engine reads the file when it shows the prompt, so the load
        // doesn't probe the file for the fence warning.
        Mode::Run => {}
        Mode::Check => {
            if let Ok(Some(t)) = files.read(&full) {
                check_fences(c, path, &t);
            }
        }
        Mode::Inline => {
            let t = files.read(&full).ok().flatten()?;
            check_fences(c, path, &t);
            return Some(ActionDef::Prompt(Prompt::Text(t)));
        }
    }
    Some(ActionDef::Prompt(Prompt::DefaultFile(
        crate::system_path_text(&full),
    )))
}

fn lower_command(
    c: &mut Checker<'_>,
    files: &Files<'_>,
    path: &YPath<'_>,
    cp: &CommandParams,
) -> SmallMap<Value> {
    let mut params = SmallMap::new();
    match &cp.run {
        Run::Shell(s) => {
            if s.trim().is_empty() {
                c.error(path, "command run is empty".to_string(), None, "CLI-11");
            }
            params.insert("run", Value::Str(s.clone()));
        }
        Run::Exec(argv) => {
            if argv.is_empty() {
                c.error(
                    path,
                    "command run is an empty list".to_string(),
                    None,
                    "CLI-11",
                );
            }
            if argv.iter().any(|a| a.contains("$SMLLM_")) {
                c.warning(
                    path,
                    "a list-form run gets no shell, so nothing expands $SMLLM_*".to_string(),
                    Some("use the string form, or read the environment in a script"),
                    "CLI-11",
                );
            }
            params.insert("run", Value::List(argv.clone()));
        }
    }
    if let Some(t) = cp.timeout_secs {
        if t == 0 {
            c.error(
                path,
                "timeoutSecs must be at least 1".to_string(),
                None,
                "CLI-11",
            );
        }
        params.insert("timeoutSecs", Value::Int(t.min(i64::MAX as u64) as i64));
    }
    // sokf-implements: CLI-11_AC-7
    if let Some(d) = &cp.cwd {
        // Compiled output contains no path of the computer that compiled it,
        // so that it has the same bytes from any folder on any computer: a
        // `cwd` that starts with `${machineDir}` compiles to one that starts
        // with a token for the folder of the file read by `smllm compile`
        // (FMT-8). Any other load replaces `${machineDir}` with the machine
        // file's folder. Every load leaves any other relative `cwd` for the
        // command host to resolve against the instance's working directory
        // (CLI-11).
        let cwd = if files.mode == Mode::Inline {
            files.compiled_cwd(d)
        } else {
            d.replace(MACHINE_DIR, &crate::system_path_text(files.dir))
        };
        params.insert("cwd", Value::Str(cwd));
    }
    params
}

/// Lower a guard (FMT-3). `states` lists the machine's states, to check
/// `visits`.
// sokf-implements: FMT-3_AC-2
pub(crate) fn lower_guard(
    c: &mut Checker<'_>,
    files: &Files<'_>,
    path: &YPath<'_>,
    g: &GuardSrc,
    states: &[&str],
) -> Option<GuardDef> {
    match g {
        GuardSrc::Command(cp) => Some(GuardDef::Host {
            kind: "command".to_string(),
            params: lower_command(c, files, path, cp),
        }),
        GuardSrc::Visits(v) => {
            if !states.contains(&v.state.as_str()) {
                c.error(
                    path,
                    format!("visits counts unknown state {}", v.state),
                    None,
                    "FMT-3",
                );
            }
            if v.at_least == 0 {
                c.warning(
                    path,
                    "visits atLeast 0 is always true".to_string(),
                    None,
                    "FMT-3",
                );
            }
            Some(GuardDef::Visits {
                state: v.state.clone(),
                at_least: v.at_least,
            })
        }
    }
}
