---
type: HowTo
id: how-to-work-in-another-folder
title: Run a machine's commands in another folder
description: Give an instance a working directory, such as a git worktree or a clone of another project, so that its guards and actions run where the agent works, and trust a folder outside the project.
order: "35"
---

# Run a machine's commands in another folder

When an agent works in a git worktree, or in a clone of another project, give its instance that folder as its working directory. smllm then runs the commands of the instance's guards and actions there, while the agent still uses the smllm tool, and the hooks still keep the agent to the machine.

## Steps

The steps use this config and machine. The guard of `fixed` passes only when `FIXED.md` exists in the instance's working directory:

**`.smllm/config.toml`**

```toml
[machines]
files = ["fix.smllm.yaml"]
```

**`.smllm/fix.smllm.yaml`**

```yaml
id: fix
description: Fix a bug in a folder of its own.
initial: FIX
meta:
  smllm: 1
  instance:
    kind: bug
    ref: { param: bugId, pattern: "^BUG-[0-9]+$", description: "The bug's id, such as BUG-7." }
  events:
    fixed:
      description: Fire after you write FIXED.md.
states:
  FIX:
    entry: { type: prompt, params: { text: "Fix the bug, write FIXED.md, then fire fixed." } }
    on:
      fixed:
        - guard: { type: command, params: { run: "test -f FIXED.md" } }
          target: DONE
        - target: FIX
  DONE:
    type: final
```

1. Create the folder in which the agent works, such as a git worktree below the project:

   ```sh
   git worktree add .claude/worktrees/bug-7
   ```

   The worktree contains the files of the project's branch, such as its `README.md`:

   **`.claude/worktrees/bug-7/README.md`**

   ```markdown
   # Example project
   ```

2. Ask the agent to enter the machine with the worktree as `cwd`. The agent passes the param to `enter` with the smllm tool, as this command does from the shell:

   ```console
   $ smllm fire --session sm-nqvfvw enter --param stateMachine=fix --param bugId=BUG-7 --param cwd=.claude/worktrees/bug-7
   <smllm>
   session sm-nqvfvw · fix › FIX · bug BUG-7
   Arrived by: enter (new bug)
   Params: stateMachine = "fix", bugId = "BUG-7", cwd = ".claude/worktrees/bug-7"
   Directory: ~/project/.claude/worktrees/bug-7
   <instructions>
   Fix the bug, write FIXED.md, then fire fixed.
   </instructions>
   </smllm>
   ```

   A relative `cwd` is relative to the session's folder, where the agent's harness started. The line `Directory:` shows the full path of the instance's working directory in each block. The agent fixes the bug in the worktree, and writes `FIXED.md` there:

   **`.claude/worktrees/bug-7/FIXED.md`**

   ```markdown
   The bug is fixed.
   ```

3. When the agent fires `fixed`, the guard runs in the worktree, so it finds the file:

   ```console
   $ smllm fire --session sm-nqvfvw fixed
   <smllm>
   session sm-nqvfvw · fix › DONE · bug BUG-7
   Arrived by: fixed from FIX
   Guard: command `test -f FIXED.md` → true
   Directory: ~/project/.claude/worktrees/bug-7
   Completed bug BUG-7. You are now in idle.
   State machines:
   - fix: Fix a bug in a folder of its own.
       bug id param bugId (pattern: ^BUG-[0-9]+$): The bug's id, such as BUG-7.
       starts at: FIX
   Fire one event: smllm({ session: "sm-nqvfvw", event, params })
   <events>
   - enter: Start a new instance of a state machine, or continue one.
       stateMachine (required, one of: fix): The state machine to enter.
       bugId (optional): The id param that the list of state machines names for the machine: an existing id or ref continues that instance, and a new ref starts one with it. Omit it to start a new instance.
       state (optional): An entry point to enter instead, or any state for an instance whose saved state no longer exists. Omit it to enter a new instance at the initial state, or an existing one at its saved state.
       cwd (optional): The instance's working directory: absolute, or relative to the session's folder. Omit it to start a new instance in the session's folder, or to keep an existing one's directory.
   </events>
   </smllm>
   ```

4. To work in a folder outside the project, create the folder, such as a clone of another project in `~/other`:

   ```sh
   git clone https://example.com/other.git ~/other
   ```

   The clone contains the other project's files, such as its `README.md`:

   **`~/other/README.md`**

   ```markdown
   # Another project
   ```

5. smllm runs a command only in a trusted folder: the project, the session's folder, the folder of a machine file, or a folder that you trusted, or a folder below one of them. Trust the clone yourself:

   ```console
   $ smllm trust ~/other
   trusted ~/other
   ```

   Then ask the agent to work on the next bug in the clone. The agent fires `enter` with the clone's path as `cwd`, and the entry block shows `Directory: ~/other`.

   To move an instance that the agent already works on, the agent fires `changeDirectory` with the new folder as `cwd`, and the reply shows `Moved: OLD → NEW`, the line `Directory: NEW`, and the events list. A relative `cwd` of `changeDirectory` is relative to the instance's current directory, as with `cd`. The instance stays in its state, and no action runs.

   Without the trust, smllm refuses the folder with `~/other is not a trusted folder; the user can trust it with smllm trust ~/other`, and the instance stays where it was.

6. To list the folders that you trusted, and to remove a trust, run:

   ```console
   $ smllm trust --show
   ~/other
   $ smllm trust --untrust ~/other
   untrusted ~/other
   ```

## Troubleshooting

- The agent can't run `smllm trust`: `smllm harness install` denies the command to the agent, so that you decide where commands run. Run it in your own shell.
- smllm refuses to `enter` an existing instance with a message that ends `; fire enter with cwd to move bug BUG-8`: the instance's directory is no longer trusted, or no longer exists, such as a removed worktree. Ask the agent to enter it with a `cwd` that exists and is trusted.
- A guard with a `cwd` param fails with `is not a trusted folder`: the param is relative to the instance's working directory, and leads out of the trusted folders. Write `${machineDir}` at the start of the param to make it relative to the machine file's folder instead. smllm trusts the folder of each machine file, and the folders below it, even for a machine of your user config, outside the project.

## See also

- [The agent's text][sokf:reference-agent-text]
- [Commands and options][sokf:reference-commands]
- [The machine file][sokf:reference-machine-file]
- [Sessions and instances][sokf:explanation-sessions-and-instances]

<!-- sokf:links -->

[sokf:explanation-sessions-and-instances]: /docs/explanation/sessions-and-instances.md
[sokf:reference-agent-text]: /docs/reference/agent-text.md
[sokf:reference-commands]: /docs/reference/commands.md
[sokf:reference-machine-file]: /docs/reference/machine-file.md
