// Publishes the WebAssembly package, packages/smllm-wasm, to npm, unless npm already
// has its version. The task publish:wasm builds the package first. As the packs'
// publish tasks do, the script refuses to run where PUBLISH_DISABLED is set, makes a
// dry run where PUBLISH_DRY_RUN is true, and authenticates with NPM_TOKEN where it is
// set, and otherwise with npm's trusted publishing.
//
// Usage: wasm-publish.mts

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";

const directory = join("packages", "smllm-wasm");

function fail(message: string): never {
  console.error(`publish:wasm: ${message}`);
  process.exit(1);
}

function npm(args: string[], inherit: boolean): number | null {
  const shell = process.platform === "win32";
  return spawnSync("npm", args, { shell, stdio: inherit ? "inherit" : "ignore" }).status;
}

const disabled = process.env.PUBLISH_DISABLED ?? "";
if (disabled !== "") {
  fail(`publishing is disabled here: ${disabled}`);
}

const manifest: unknown = JSON.parse(readFileSync(join(directory, "package.json"), "utf8"));
if (
  typeof manifest !== "object" ||
  manifest === null ||
  !("name" in manifest) ||
  !("version" in manifest) ||
  typeof manifest.name !== "string" ||
  typeof manifest.version !== "string"
) {
  fail(`${directory}/package.json has no name or version`);
}

const spec = `${manifest.name}@${manifest.version}`;
if (npm(["view", spec, "version"], false) === 0) {
  console.log(`publish:wasm: ${spec} is already published`);
} else {
  const tag = manifest.version.includes("-") ? "next" : "latest";
  const args = ["publish", `./${directory}`, "--tag", tag];
  if (process.env.PUBLISH_DRY_RUN === "true") {
    args.push("--dry-run");
  }
  const token = process.env.NPM_TOKEN;
  if (token !== undefined && token !== "") {
    args.push(`--//registry.npmjs.org/:_authToken=${token}`);
  }
  if (npm(args, true) !== 0) {
    fail(`npm publish failed for ${spec}`);
  }
}
