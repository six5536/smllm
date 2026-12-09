# Contributing to smllm

This guide explains how to report a bug or ask for a feature, and how to build smllm from this repository. This repository is a read-only mirror of smllm. An export from the project's own repository creates one commit here for each release, and nobody commits to the mirror directly.

- [Report a bug or ask for a feature](#report-a-bug-or-ask-for-a-feature)
- [Build smllm](#build-smllm)

## Report a bug or ask for a feature

Open an issue with the bug report template or the feature request template. A pull request can't be merged here, because the next release replaces the whole tree. When you have a change in mind, describe it in an issue. If you have a patch, include it in the issue.

## Build smllm

The project pins its toolchains in `rust-toolchain.toml` and `.mise.toml`, which [mise](https://mise.jdx.dev/) installs. These commands install the toolchains and build the CLI:

```sh
mise install
cargo build --locked -p smllm
```

The build downloads `agent-harness-adapter-core`, the crate that installs smllm into each agent's harness, from crates.io. Its source is in the [agent-harness-adapter](https://github.com/six5536/agent-harness-adapter) repository.

To build the npm packages as the release does, install the JavaScript workspace, then build the binary of one platform and the WebAssembly package:

```sh
mise run setup
mise run build:release:ubuntu:linux-x64
mise run build:wasm
```

`mise task ls --hidden` lists the build task of each platform, such as `build:release:macos:darwin-arm64`. The release builds each binary on a runner with the binary's operating system. `mise run build:wasm` installs the nightly toolchain pinned by `scripts/build-wasm.mjs`, and mise installs `wasm-bindgen` at the version of the `wasm-bindgen` crate in `Cargo.lock`.

Check a patch with `mise run lint` and `mise run test`.

`clippy.toml` bans the code that makes the WebAssembly package larger, such as the standard library's sorts and `BTreeMap`, in the crates that the package links: `smllm-core`, `smllm-json`, and `smllm-wasm`. The reason for each ban says what to use instead.

The release workflow is `.github/workflows/publish.yml`. It builds the five binaries, smoke-tests them, builds the WebAssembly package, publishes the crates and the packages, creates the GitHub release with the notes from the tag's message, and publishes the documentation site. The GitHub releases contain the notes of every release, and they are the project's changelog.
