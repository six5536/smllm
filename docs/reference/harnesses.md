---
type: Reference
id: reference-harnesses
title: Harnesses
description: The harnesses that smllm connects to, what `smllm harness install` writes for each, and the Claude Code plugin.
order: "20"
---

# Harnesses

This page lists what `smllm harness install` writes, then what each harness supports, then the Claude Code plugin. A harness is the program that runs the agent, such as Claude Code or Codex.

- [Install](#install)
- [What each harness supports](#what-each-harness-supports)
- [The Claude Code plugin](#the-claude-code-plugin)

## Install

`smllm harness install` connects smllm to one or more harnesses:

```sh
smllm harness install claude          # CLAUDE.md/AGENTS.md block, .mcp.json, hooks, permission,
                                      # status line skill
smllm harness install claude codex    # several at once; AGENTS.md and .mcp.json written once
smllm harness install all             # every harness: claude codex factory gemini copilot cursor pi opencode kilo qwen devin agents
smllm harness status all              # what is installed, part by part
```

`--scope` says where the integration goes: the project (`--scope project`, the default), your user (`--scope user`), or git-ignored local settings (`--scope local`, for Claude Code and Copilot only).

Each harness gets as much as it can take of three parts: the instructions block, the hooks (`smllm harness hook HARNESS EVENT`), and the `smllm` MCP server. smllm writes each part where the harness reads it. The report lists what a harness can't take (`unsupported`), what you still have to do or should know (`note`), for example trust the folder in Codex or Pi, or that a harness runs no hooks for its sub-agents or has no tool with which a sub-agent hands back its report, and what might go wrong (`warning`), for example that Cursor might load the hooks of both Claude Code and Cursor.

The `permissions` part allows the agent to call the smllm tool, where the harness has an allow list, and denies the agent the command `smllm trust`, where the harness can deny a command, such as with `Bash(smllm trust *)` in Claude Code. Then only you, not the agent, trust the folders in which a machine's commands run. The report of a harness that can't deny a command has a note that says so.

When you install Claude Code with another harness that reads `AGENTS.md`, in a project that has neither `AGENTS.md` nor `CLAUDE.md`, smllm writes the instructions block once, into `AGENTS.md`, and creates `CLAUDE.md` with the line `@AGENTS.md`, so that Claude Code reads the same block.

### Overwrite a part that you edited

An install leaves alone a part edited by hand, and the report marks it `edited`. To overwrite such a part, name it with `--force`:

```sh
smllm harness install claude --force instructions,hooks   # or --force instructions --force hooks
smllm harness install claude --force all                  # every part not declined by the config
```

Give `all` alone, because smllm refuses `all` together with another part.

If an earlier version of smllm installed a part whose content a later version changed, the report also shows the part as `edited`, with a warning that its record is from an older version. Overwrite the part once with `--force`.

### Decline a part

To leave a part out, list it under the harness in `.smllm/config.toml`, which an install reads at project scope and at local scope, or, for `--scope user`, in smllm's user config, such as `~/.config/smllm/config.toml` on Linux:

```toml
[harness.claude]
without = ["statusline"]
```

No command writes this list. Claude Code's parts are `instructions`, `hooks`, `mcp`, `permissions`, and `statusline`, and `smllm harness status HARNESS` lists the parts of any harness.

The report shows a declined part as `skipped`. `--force all` leaves the part out, and an install with the part in `--force` fails without writing anything.

## What each harness supports

The hooks differ by harness:

- **Claude Code, Codex, Factory, Gemini CLI, Qwen Code, Devin, and Cursor**: smllm uses their own hooks. The agent gets the session when it starts, and smllm blocks a stop. In Claude Code and Codex, each sub-agent also gets a separate session when it starts, and smllm blocks its stop in the same way. In Claude Code's auto mode, where a sub-agent hands back its report with a tool, smllm refuses the hand-back while the sub-agent's state machine waits for an event, and shows the sub-agent the events that it can fire, unless smllm has already shown them since the sub-agent's last event. So the sub-agent is refused at most once after each event, and a second hand-back in a row goes through. After a hand-back goes through, smllm also lets the sub-agent's stops through until the sub-agent fires an event or Claude Code starts it again.
- **Pi, OpenCode, and Kilo Code**: these harnesses have no hooks config, so smllm installs a Pi extension or an OpenCode or Kilo plugin that runs the same hook command. The agent gets the session with the first prompt. A blocked stop works in OpenCode's terminal user interface (TUI) and server, but not in `opencode run`.
- **GitHub Copilot**: Copilot gets the tool and the instructions. smllm can't show Copilot the session, so its hooks stay quiet: the agent starts with `enter`, and smllm doesn't block a stop.
- **`agents`**: any other agent that reads `AGENTS.md` gets only the instructions block, with no hooks and no MCP server. The agent fires events with `smllm fire` from the shell.

## The Claude Code plugin

Claude Code can also take smllm as a plugin:

```sh
claude plugin marketplace add six5536/smllm && claude plugin install smllm@smllm
```

Use either the plugin or `smllm harness install claude`, not both, because with both the hooks and the MCP server run twice. With the plugin, the tool is named `mcp__plugin_smllm_smllm__smllm`. `harness install` approves the tool in advance in the project settings, and with the plugin, Claude Code asks for permission the first time instead.
