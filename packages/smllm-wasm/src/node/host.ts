// The Node.js command host (WASM-3): `command` guards and actions run as the
// CLI runs them (CLI-11). Host methods are synchronous, so commands run with
// `spawnSync`. On Unix the command is started detached, as the leader of its
// own process group, and a timeout kills that whole group, so what the
// command started dies with it. Its output goes to a file, not a pipe, so a
// process it leaves running can't hold the call open. On Windows the
// command's own process is killed, as the CLI does.

import { type SpawnSyncOptions, spawnSync } from "node:child_process";
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, parse, sep } from "node:path";

import type { Host } from "../types.js";

/** `timeoutSecs` default (CLI-11), as the CLI's. */
export const DEFAULT_TIMEOUT_SECS = 60;
const TAIL_CHARS = 400;
/**
 * The token at the start of a compiled `cwd` that represents the folder of
 * the file read by `smllm compile` (FMT-8).
 */
const CONFIG_DIR = "${configDir}";

/** The last `TAIL_CHARS` characters of `text`, on one line (as the CLI's). */
function tail(text: string): string {
  const chars = [...text.trim()];
  const cut = chars.length > TAIL_CHARS;
  const s = chars.slice(-TAIL_CHARS).join("").split(/\s+/).filter(Boolean).join(" ");
  return cut ? `…${s}` : s;
}

/**
 * The folder of a command's `params.cwd`: a leading `${configDir}` becomes
 * `configDir`, and any other relative path is relative to the instance's
 * working directory, as in the CLI. Without a `cwd`, the folder is the
 * instance's working directory, when there is one. An empty `configDir` or
 * instance working directory leaves the path relative to the process's own
 * folder. The paths are joined as text, not resolved, so the system resolves
 * a `..` from the target of a symbolic link, as for the CLI.
 */
// sokf-implements: WASM-3_AC-2
function commandCwd(cwd: unknown, instanceCwd: string, configDir: string): string | undefined {
  if (typeof cwd !== "string") {
    return instanceCwd || undefined;
  }
  if (cwd.startsWith(CONFIG_DIR)) {
    return (configDir || ".") + cwd.slice(CONFIG_DIR.length);
  }
  if (!instanceCwd) {
    return cwd;
  }
  if (process.platform === "win32") {
    // As Rust's `Path::join`: a path with a drive or a UNC prefix replaces
    // the base, and one with a root but no drive keeps the base's drive.
    if (/^([A-Za-z]:|[\\/]{2})/.test(cwd)) {
      return cwd;
    }
    if (/^[\\/]/.test(cwd)) {
      return parse(instanceCwd).root.replace(/[\\/]$/, "") + cwd;
    }
  } else if (isAbsolute(cwd)) {
    return cwd;
  }
  return /[\\/]$/.test(instanceCwd) ? instanceCwd + cwd : instanceCwd + sep + cwd;
}

/** A command's failure text, `""` when it passed. */
// sokf-implements: WASM-3_AC-3
function runCommand(
  params: Record<string, unknown>,
  env: Record<string, string>,
  instanceCwd: string,
  configDir: string,
  timeoutSecs: number,
): string {
  const run = params.run;
  let argv: string[];
  if (typeof run === "string") {
    argv = process.platform === "win32" ? ["cmd", "/C", run] : ["sh", "-c", run];
  } else if (Array.isArray(run) && run.length > 0 && run.every((a) => typeof a === "string")) {
    argv = run;
  } else {
    return "no run param";
  }
  const cwd = commandCwd(params.cwd, instanceCwd, configDir);
  const secs = typeof params.timeoutSecs === "number" ? params.timeoutSecs : timeoutSecs;
  const unix = process.platform !== "win32";
  const dir = mkdtempSync(join(tmpdir(), "smllm-command-"));
  const out = join(dir, "out");
  const fd = openSync(out, "w");
  try {
    // `detached` is honoured by spawnSync as by spawn, though its typings
    // omit it; the test that a timed-out grandchild dies guards this.
    const options: SpawnSyncOptions & { detached: boolean } = {
      cwd,
      env: { ...process.env, ...env },
      stdio: ["ignore", fd, fd],
      timeout: secs * 1000,
      killSignal: "SIGKILL",
      // Its own session and process group (spawnSync honours it as spawn
      // does), so a timeout can kill what it started too.
      detached: unix,
      windowsVerbatimArguments: argv[0] === "cmd",
      windowsHide: true,
    };
    const r = spawnSync(argv[0]!, argv.slice(1), options);
    const timedOut = (r.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT";
    if (timedOut) {
      if (unix && r.pid) {
        // The leader is gone; the rest of its group goes too. A group id is
        // not reused while members remain.
        try {
          process.kill(-r.pid, "SIGKILL");
        } catch {
          // Nothing left in the group.
        }
      }
      return `timed out after ${secs}s`;
    }
    if (r.error) {
      return `could not start: ${r.error.message}`;
    }
    return failure(r.status, r.status === 0 ? "" : readFileSync(out, "utf8"));
  } finally {
    closeSync(fd);
    rmSync(dir, { recursive: true, force: true });
  }
}

function failure(status: number | null, output: string): string {
  if (status === 0) {
    return "";
  }
  const code = status === null ? "killed by a signal" : `exited ${status}`;
  const t = tail(output);
  return t ? `${code}: ${t}` : code;
}

/**
 * A host that runs `command` guards and actions. `configDir` is the folder
 * of the config or machine file read by `smllm compile`. The host replaces
 * `${configDir}` at the start of a command's `cwd` with this folder.
 * Spread it into your host: `new Engine(compiled, { ...nodeHost({ configDir }), ... })`.
 */
export function nodeHost(options: { configDir: string; timeoutSecs?: number }): Host {
  const { configDir, timeoutSecs = DEFAULT_TIMEOUT_SECS } = options;
  const exec = (kind: string, params: Record<string, unknown>, env: Record<string, string>, cwd: string) =>
    kind === "command" ? runCommand(params, env, cwd, configDir, timeoutSecs) : `${kind} is not supported`;
  return {
    supports: (kind) => kind === "command",
    check: (kind, params, env, cwd) => exec(kind, params, env, cwd) === "",
    run: (kind, params, env, cwd) => exec(kind, params, env, cwd),
  };
}
