//! `harness install|status` for every built-in harness (HARN-1, HARN-2).

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use agent_harness_adapter_core::{
    DeclinedStore, ExternalPart, Harness, InstallOptions, InstallResult, Integration, Part, Scope,
    State, TomlDeclined, Tool, harness,
    hook::Event,
    install,
    integration::{Hook, McpServer},
    status,
};
use serde_json::json;

use crate::{
    cli::HarnessArgs,
    commands::{hook, statusline},
    error::{Error, Result},
    output::{self, EXIT_OK},
    paths::{self, CONFIG_FILE, PROJECT_DIR},
};

/// The short orientation block for the instructions file read by each
/// harness (D29). The MCP tool description contains the full rules.
// sokf-implements: HARN-2_AC-2
pub const INSTRUCTIONS_BLOCK: &str = "\
## smllm

smllm state machines guide the work in this project. Everything smllm says is fenced in \
`<smllm>…</smllm>`. Follow its `<instructions>`. When the work is done, fire one of its \
`<events>` with the `smllm` MCP tool, and pass the session key from the `<smllm>` header. \
Before you stop to ask the user something, fire `yield`. Use only the session key that smllm gave you; \
a sub-agent uses the key from its own start block.
";

/// The harness name that means every built-in harness.
pub const ALL: &str = "all";

/// The part name of `--force` that means every part that isn't declined.
const ALL_PARTS: &str = "all";

/// The parts for Claude Code only, added to the integration's items: the
/// status line skill, and at user scope the MCP server (part `mcp`), which
/// the Claude Code harness doesn't render from the items at that scope.
/// These parts and the items' `permissions` keep the part names
/// of smllm 0.2, so that the parts declined under smllm 0.2 are still
/// declined.
// sokf-implements: HARN-1_AC-5
const STATUSLINE: &str = "statusline";
const MCP_USER: &str = "mcp";

fn server() -> McpServer {
    McpServer::stdio("smllm", "smllm", ["mcp"])
}

/// The `claude` CLI. On Windows `Command` looks only for `claude.exe` on
/// PATH, and an npm install of Claude Code is `claude.cmd`, so look for both.
fn claude() -> Command {
    #[cfg(windows)]
    if let Some(found) = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .flat_map(|dir| ["claude.exe", "claude.cmd"].map(|name| dir.join(name)))
            .find(|p| p.is_file())
    }) {
        return Command::new(found);
    }
    Command::new("claude")
}

/// The registration of the MCP server at user scope, through `claude mcp`,
/// never by an edit of `~/.claude.json` (HARN-1). smllm only reads that
/// file, to observe the registration.
// sokf-implements: HARN-1_AC-4
#[derive(Debug)]
struct ClaudeMcpUser {
    claude_json: PathBuf,
}

impl ExternalPart for ClaudeMcpUser {
    fn location(&self) -> String {
        "claude mcp (user)".into()
    }

    fn expected(&self) -> String {
        server().to_json().to_string()
    }

    fn observe(&self) -> agent_harness_adapter_core::Result<Option<String>> {
        let Ok(text) = std::fs::read_to_string(&self.claude_json) else {
            return Ok(None);
        };
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        Ok(doc.pointer("/mcpServers/smllm").map(|s| {
            json!({ "command": s.get("command").cloned().unwrap_or_default(), "args": s.get("args").cloned().unwrap_or_default() })
                .to_string()
        }))
    }

    fn write(&self) -> agent_harness_adapter_core::Result<()> {
        let _ = claude()
            .args(["mcp", "remove", "--scope", "user", "smllm"])
            .output();
        let out = claude()
            .args([
                "mcp",
                "add-json",
                "--scope",
                "user",
                "smllm",
                &self.expected(),
            ])
            .output()
            .map_err(|e| {
                agent_harness_adapter_core::Error::Refused(format!("could not run claude: {e}"))
            })?;
        if out.status.success() {
            Ok(())
        } else {
            Err(agent_harness_adapter_core::Error::Refused(format!(
                "claude mcp add-json failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }
}

/// smllm as a harness-adapter tool.
pub struct Smllm {
    project: PathBuf,
    home: PathBuf,
    user_config: PathBuf,
}

impl Smllm {
    /// The tool for a project. The project is the folder of the config given
    /// by `--config` or `SMLLM_CONFIG`, else of the nearest project
    /// config, or the parent of that folder when the folder is `.smllm/`.
    /// Without a config, the project is `cwd`.
    pub fn new(cwd: &Path, explicit: Option<&Path>) -> Result<Self> {
        let config = paths::explicit(explicit)
            .map(|p| cwd.join(p))
            .or_else(|| paths::project_config(cwd));
        let project = config
            .and_then(|c| {
                let dir = c.parent()?;
                if dir.file_name().is_some_and(|n| n == PROJECT_DIR) {
                    dir.parent().map(Path::to_path_buf)
                } else {
                    Some(dir.to_path_buf())
                }
            })
            .unwrap_or_else(|| cwd.to_path_buf());
        Ok(Self {
            project,
            home: paths::home_dir()?,
            user_config: paths::user_config_dir()?,
        })
    }

    /// Where Claude Code looks for `statusLine`, in precedence order.
    fn settings(&self, scope: Scope) -> Vec<PathBuf> {
        let user = self.home.join(".claude/settings.json");
        match scope {
            Scope::User => vec![user],
            _ => vec![
                self.project.join(".claude/settings.local.json"),
                self.project.join(".claude/settings.json"),
                user,
            ],
        }
    }
}

impl Tool for Smllm {
    fn name(&self) -> &str {
        "smllm"
    }

    fn harnesses(&self) -> Vec<Arc<dyn Harness>> {
        harness::builtin()
    }

    // sokf-implements: HARN-2_AC-1
    // sokf-implements: HARN-2_AC-3
    // sokf-implements: HARN-1_AC-2
    fn integration(&self, scope: Scope) -> Integration {
        let mut i = Integration::new()
            .instructions(INSTRUCTIONS_BLOCK)
            .mcp_server(server())
            .allow_mcp_tool("smllm", "smllm")
            // Only the user can trust a folder, so the agent can't run `smllm trust`.
            // sokf-implements: HARN-1_AC-16
            .deny_command("smllm trust");
        for e in hook::EVENTS {
            let h = Hook::new(e, hook::COMMAND);
            // The hook before a tool runs only before a sub-agent's
            // hand-back, and the adapter installs it only for a harness with
            // that tool.
            // sokf-implements: HARN-1_AC-15
            i = i.hook(if e == Event::PreTool {
                h.tool(hook::HANDBACK)
            } else {
                h
            });
        }
        // These parts are for Claude Code only, because the adapter has no
        // neutral item for them.
        if scope != Scope::Local {
            // sokf-implements: HARN-1_AC-7
            // sokf-implements: HARN-1_AC-6
            i = i.part(
                "claude",
                Part::files(
                    STATUSLINE,
                    ".claude/skills/smllm-statusline",
                    vec![("SKILL.md".into(), statusline::SKILL.into())],
                ),
            );
        }
        if scope == Scope::User {
            i = i.part(
                "claude",
                Part::external(
                    MCP_USER,
                    Arc::new(ClaudeMcpUser {
                        claude_json: self.home.join(".claude.json"),
                    }),
                ),
            );
        }
        i
    }

    fn root(&self, scope: Scope) -> agent_harness_adapter_core::Result<PathBuf> {
        Ok(match scope {
            Scope::User => self.home.clone(),
            _ => self.project.clone(),
        })
    }

    fn record_path(&self, scope: Scope) -> agent_harness_adapter_core::Result<PathBuf> {
        Ok(match scope {
            Scope::User => self.user_config.join("harness.toml"),
            Scope::Local => self.project.join(PROJECT_DIR).join("harness.local.toml"),
            _ => self.project.join(PROJECT_DIR).join("harness.toml"),
        })
    }

    // The adapter only reads the declines, so no install writes one.
    // sokf-implements: HARN-1_AC-12
    fn declined_store(
        &self,
        scope: Scope,
    ) -> agent_harness_adapter_core::Result<Box<dyn DeclinedStore + '_>> {
        Ok(Box::new(match scope {
            // Show the user config's real path, because its folder differs
            // by platform and with `XDG_CONFIG_HOME`.
            Scope::User => {
                let path = self.user_config.join(CONFIG_FILE);
                let shown = smllm_format::path_text(&path);
                TomlDeclined::new(path, shown)
            }
            _ => TomlDeclined::new(
                self.project.join(PROJECT_DIR).join(CONFIG_FILE),
                ".smllm/config.toml",
            ),
        }))
    }
}

/// The ids of the harnesses listed in `names`, where `all` means every
/// built-in harness with files at `scope`.
// sokf-implements: HARN-1_AC-3
pub fn harness_ids(names: &[String], scope: Scope) -> Vec<String> {
    if names.iter().any(|n| n == ALL) {
        return harness::builtin()
            .iter()
            .filter(|h| h.scopes().contains(&scope))
            .map(|h| h.id().to_string())
            .collect();
    }
    names.to_vec()
}

/// `smllm harness install`, with the parts of `--force` in `force`, or
/// `smllm harness status` if `force` is `None`.
// sokf-implements: HARN-1_AC-2
// sokf-implements: HARN-1_AC-1
pub fn run(args: &HarnessArgs, force: Option<&[String]>, explicit: Option<&Path>) -> Result<u8> {
    let cwd = paths::cwd()?;
    let tool = Smllm::new(&cwd, explicit)?;
    let scope: Scope = args.scope.parse()?;
    let ids = harness_ids(&args.names, scope);
    // Given `all` with other parts, the adapter forces every part that isn't
    // declined and checks none of the others, so it wouldn't refuse a
    // declined or unknown part.
    // sokf-implements: HARN-1_AC-14
    if let Some(parts) = force
        && parts.iter().any(|p| p == ALL_PARTS)
        && parts.iter().any(|p| p != ALL_PARTS)
    {
        return Err(Error::msg(
            "--force all forces every part that isn't declined, so give it without other parts",
        ));
    }
    let result = match force {
        // The adapter interprets `all`, and refuses a forced part that no
        // named harness has or that the config declines (HARN-1).
        // sokf-implements: HARN-1_AC-9
        // sokf-implements: HARN-1_AC-10
        // sokf-implements: HARN-1_AC-11
        Some(parts) => install(
            &tool,
            &InstallOptions::new(&ids, scope).force_parts(parts.iter().cloned()),
        )?,
        None => status(&tool, &ids, scope)?,
    };
    // The JSON and the text report both contain the adapter's warnings.
    // sokf-implements: HARN-1_AC-13
    if args.json {
        output::json(&result)?;
    } else {
        output::text(&result.to_text())?;
        let scope_arg = if scope == Scope::Project {
            String::new()
        } else {
            format!(" --scope {}", args.scope)
        };
        // The note gives one command for each harness, because a part
        // declined by another named harness can't be forced in the same
        // install.
        let commands: Vec<String> = edited_parts(&result)
            .iter()
            .map(|(h, parts)| {
                format!(
                    "`smllm harness install {h}{scope_arg} --force {}`",
                    parts.join(",")
                )
            })
            .collect();
        if !commands.is_empty() {
            eprintln!(
                "note: parts marked edited were changed by hand, so smllm left them alone; \
                 to overwrite them, run {}",
                commands.join(" and ")
            );
        }
        let skill = result
            .harness("claude")
            .and_then(|h| h.parts.iter().find(|p| p.part == STATUSLINE));
        if skill.is_some_and(|p| p.state != State::Skipped)
            && let Some(note) = statusline::hint(&tool.settings(scope), &tool.home)
        {
            eprintln!("{note}");
        }
    }
    Ok(EXIT_OK)
}

/// The harnesses of `result` with parts edited by hand and left alone by the
/// install, each with the names of those parts, in the order of the report.
fn edited_parts(result: &InstallResult) -> Vec<(&str, Vec<&str>)> {
    let mut out = Vec::new();
    for h in &result.harnesses {
        let parts: Vec<&str> = h
            .parts
            .iter()
            .filter(|p| p.state == State::Edited && p.action.is_none())
            .map(|p| p.part.as_str())
            .collect();
        if !parts.is_empty() {
            out.push((h.harness.as_str(), parts));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: HARN-2_AC-2
    // sokf-tests: AGT-4_AC-2
    #[test]
    fn agent_facing_rules_are_a_stable_contract() {
        insta::assert_snapshot!("instructions_block", INSTRUCTIONS_BLOCK);
        insta::assert_snapshot!("tool_description", crate::commands::mcp::description());
    }

    // sokf-tests: HARN-1_AC-3
    #[test]
    fn all_is_every_harness_with_the_scope() {
        let all = vec![ALL.to_string()];
        assert_eq!(
            harness_ids(&all, Scope::Project),
            [
                "claude", "codex", "factory", "gemini", "copilot", "cursor", "pi", "opencode",
                "kilo", "qwen", "devin", "agents"
            ]
        );
        assert_eq!(harness_ids(&all, Scope::Local), ["claude", "copilot"]);
        let some = vec!["codex".to_string(), "claude".to_string()];
        assert_eq!(harness_ids(&some, Scope::User), some);
    }
}
