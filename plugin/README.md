# smllm Claude Code plugin

This plugin installs smllm into Claude Code with one command. It contains three parts:

- The hooks `SessionStart`, `UserPromptSubmit`, `Stop`, `SubagentStart`, and `SubagentStop`, which
  run `smllm harness hook claude session-start|prompt-submit|stop|subagent-start|subagent-stop`,
  and the `PreToolUse` hook for the tool `SubagentHandback`, which runs
  `smllm harness hook claude pre-tool`. The sub-agent hooks give each sub-agent a separate
  session, and block the sub-agent's stop with the events list, as the `Stop` hook does for the
  main agent. While a sub-agent's state machine waits for an event, the `PreToolUse` hook refuses
  the sub-agent's hand-back of its report once after each event.
- The `smllm` MCP server.
- The `smllm-statusline` skill. To use it, ask Claude to "add smllm to my status line". The
  [status line guide](../docs/how-to/show-smllm-in-the-status-line.md) has the details.

The plugin wires up the same parts that `smllm harness install claude` writes into a project,
except the instructions block in `AGENTS.md` or `CLAUDE.md`. The plugin has no need of the block,
because the description of the MCP tool carries the same rules.

To install the plugin, install the `smllm` binary that it calls, then add the marketplace and the
plugin:

```sh
npm install -g @six5536/smllm      # the binary the plugin calls
claude plugin marketplace add six5536/smllm
claude plugin install smllm@smllm
```

Then add a `.smllm/config.toml` to a project with `smllm init`.
