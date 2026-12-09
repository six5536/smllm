#!/usr/bin/env node
// Builds packages/smllm-wasm: cargo (the wasm profile, for size, for wasm32,
// with std rebuilt for size on a pinned nightly), then wasm-bindgen (the web
// and bundler targets), then wasm-opt -Oz, once for the module that both
// targets share. Prints the size of the .wasm file (WASM-7). Also regenerates
// the compiled machines of the smoke test from examples/issue-fix, of the
// host-driven test from examples/ticket-triage, and of the wasm example
// (examples/wasm).
//
// Needs rustup (the script installs NIGHTLY with rust-src and the wasm32
// target), wasm-bindgen-cli matching the wasm-bindgen crate version, and the
// `binaryen` and `typescript` npm devDependencies (wasm-opt, tsc).

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, readFileSync, statSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve } from "node:path";

// WASM-5: raised from 134 KiB to 150 KiB when JSON params left 1.7 KB of
// headroom, to 165 KiB when the host-driven mode and the audit left 256
// bytes, and to 215 KiB so that the work codes features first and optimises
// the size afterwards.
const BUDGET = 215 * 1024;
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const pkg = join(root, "packages/smllm-wasm");
// The build rebuilds std for size, and makes a panic a bare trap. Both need
// nightly-only flags, so only the wasm build uses one dated nightly, and the
// CLI stays on stable.
const NIGHTLY = "nightly-2026-09-26";
const run = (cmd, args, env) =>
  execFileSync(cmd, args, { cwd: root, stdio: "inherit", env: env && { ...process.env, ...env } });

run("rustup", [
  "toolchain",
  "install",
  NIGHTLY,
  "--profile",
  "minimal",
  "--component",
  "rust-src",
  "--target",
  "wasm32-unknown-unknown",
]);
const rustc = (...args) =>
  execFileSync("rustc", [`+${NIGHTLY}`, ...args], { cwd: root, encoding: "utf8" }).trim();
const cargoHome = process.env.CARGO_HOME ?? join(homedir(), ".cargo");
const rustSrc = join(rustc("--print", "sysroot"), "lib/rustlib/src/rust");
const commit = rustc("-vV").match(/^commit-hash: (\S+)$/m)[1];
// The package contains no path of the machine that built it: a panic location
// refers to a crate by one of these prefixes, not by the builder's home folder.
const rustflags = [
  `--remap-path-prefix=${cargoHome}=/cargo`,
  `--remap-path-prefix=${root}=/smllm`,
  // Where std's own paths already point (its prebuilt paths are /rustc/<commit>).
  `--remap-path-prefix=${rustSrc}=/rustc/${commit}`,
  "-Zunstable-options",
  "-Cpanic=immediate-abort",
  // A panic is a bare trap, so nothing reads its file and line: dropping
  // them leaves no source path in the binary and saves about 150 bytes gzipped.
  "-Zlocation-detail=none",
];
// prettier-ignore
run("cargo", [
  `+${NIGHTLY}`, "build", "--profile", "wasm", "--locked", "-p", "smllm-wasm", "--target", "wasm32-unknown-unknown",
  "-Zbuild-std=std,panic_abort", "-Zbuild-std-features=optimize_for_size",
], {
  CARGO_ENCODED_RUSTFLAGS: rustflags.join("\x1f"),
});
// cargo builds into CARGO_TARGET_DIR when it is set, as the export's verify sets it.
const targetDir = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const raw = join(targetDir, "wasm32-unknown-unknown/wasm/smllm_wasm.wasm");
const targets = ["web", "bundler"];
const moduleOf = (target) => join(pkg, "wasm", target, "smllm_wasm_bg.wasm");
for (const target of targets) {
  const out = join(pkg, "wasm", target);
  rmSync(out, { recursive: true, force: true });
  run("wasm-bindgen", ["--target", target, "--out-dir", out, raw]);
}
// wasm-bindgen writes the same module for both targets, and only their
// JavaScript differs, so wasm-opt runs once and the second target takes a copy.
// wasm-opt -Oz --converge takes about 5 s for each module.
const same = targets.every((t) =>
  readFileSync(moduleOf(t)).equals(readFileSync(moduleOf(targets[0]))),
);
for (const target of same ? targets.slice(0, 1) : targets) {
  const wasm = moduleOf(target);
  // The producers and target-features sections describe the toolchain, and
  // nothing reads them. --converge repeats the passes while they still shrink
  // the file, and saves about 160 bytes gzipped.
  run(join(root, "node_modules/.bin/wasm-opt"), [
    "-Oz",
    "--converge",
    "--strip-producers",
    "--strip-target-features",
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "-o",
    wasm,
    wasm,
  ]);
}
if (same)
  for (const target of targets.slice(1)) copyFileSync(moduleOf(targets[0]), moduleOf(target));
{
  const wasm = moduleOf("web");
  const bytes = statSync(wasm).size;
  console.log(
    `smllm_wasm_bg.wasm: ${bytes} bytes (${(bytes / 1024).toFixed(1)} KiB, budget ${BUDGET / 1024} KiB)`,
  );
  // sokf-tests: WASM-5_AC-1
  if (bytes > BUDGET) {
    console.error(`error: smllm_wasm_bg.wasm is over its ${BUDGET / 1024} KiB budget (WASM-7)`);
    process.exit(1);
  }
  const text = readFileSync(wasm, "latin1");
  for (const path of [homedir(), cargoHome, root, rustSrc]) {
    if (text.includes(path)) {
      console.error(`error: smllm_wasm_bg.wasm holds the build path ${path}`);
      process.exit(1);
    }
  }
}
// Builds the typed layer, TypeScript over the raw build. A type error fails
// the build.
run(join(root, "node_modules/.bin/tsc"), ["-p", pkg]);
// The tests stay out of the public mirror, so the mirror's build has no test
// folder to write the smoke test's machines into.
if (existsSync(join(pkg, "test"))) {
  run("cargo", [
    "run",
    "--quiet",
    "--locked",
    "-p",
    "smllm",
    "--",
    "compile",
    "examples/issue-fix/config.toml",
    "-o",
    "packages/smllm-wasm/test/issue-fix.json",
  ]);
  run("cargo", [
    "run",
    "--quiet",
    "--locked",
    "-p",
    "smllm",
    "--",
    "compile",
    "examples/ticket-triage/config.toml",
    "-o",
    "packages/smllm-wasm/test/ticket-triage.json",
  ]);
}
run("cargo", [
  "run",
  "--quiet",
  "--locked",
  "-p",
  "smllm",
  "--",
  "compile",
  "examples/wasm/config.toml",
  "-o",
  "examples/wasm/machines.json",
]);
