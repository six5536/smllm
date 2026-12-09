// Lists or sets the version in the manifest of the Claude Code plugin,
// plugin/.claude-plugin/plugin.json, for the tasks version:list:plugin and
// version:set:plugin, through which the release sets one version everywhere.
// The set replaces only the version's value in the file's text, so that the
// file keeps the layout that the formatter gave it.
//
// Usage: plugin-version.mts list | set <version>

import { readFileSync, writeFileSync } from "node:fs";
import process from "node:process";

const manifestPath = "plugin/.claude-plugin/plugin.json";
const versionField = /^(\s*"version":\s*")[^"]*(")/mu;

function fail(message: string): never {
  console.error(`plugin-version: ${message}`);
  process.exit(1);
}

const text = readFileSync(manifestPath, "utf8");
const manifest: unknown = JSON.parse(text);
if (
  typeof manifest !== "object" ||
  manifest === null ||
  !("version" in manifest) ||
  typeof manifest.version !== "string" ||
  !versionField.test(text)
) {
  fail(`${manifestPath} has no version`);
}

const command = process.argv.at(2);
const version = process.argv.at(3);
if (command === "list") {
  console.log(`${manifestPath} ${manifest.version}`);
} else if (command === "set" && version !== undefined) {
  writeFileSync(manifestPath, text.replace(versionField, `$1${version}$2`));
} else {
  fail("usage: plugin-version.mts list | set <version>");
}
