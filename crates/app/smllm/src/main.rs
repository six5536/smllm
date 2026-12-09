//! The entry point of the smllm CLI.
// Under the nightly coverage job (cargo-llvm-cov sets `coverage_nightly`),
// turn on the attribute that excludes untestable glue code from coverage.
// The stable toolchain of normal builds and tests ignores this line.
#![cfg_attr(coverage_nightly, feature(coverage_attribute))]
#![warn(missing_docs)]
// The crate's clippy.toml bans `Path::display`, but the tests can print a
// path as the system does.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod cache;
mod cli;
mod commands;
mod error;
mod host;
mod load_cache;
mod man;
mod output;
mod paths;
mod picture;
mod runtime;
mod store;
mod trust;
use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use crate::{
    cli::{
        Cli, Command, CompletionsArgs, HarnessCommand, InfoCommand, InstanceCommand, SessionCommand,
    },
    commands::{config, graph, harness, hook, mcp, state, statusline},
    error::Result,
};

fn main() -> ExitCode {
    agent_harness_adapter_core::cli::finish(run())
}

fn run() -> Result<u8> {
    let cli = Cli::parse();
    if cli.version {
        // `name x.y.z`, the usual form for a CLI, so that output pasted into
        // a bug report identifies the program.
        output::text(&format!(
            "{} {}\n",
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION")
        ))?;
        return Ok(output::EXIT_OK);
    }
    let Some(command) = cli.command else {
        Cli::command().print_help().ok();
        return Ok(output::EXIT_OK);
    };
    let explicit = cli.config.as_deref();
    match command {
        Command::Init(a) => config::init(&a),
        Command::New(a) => config::new(&a, explicit),
        Command::Validate(a) => config::validate(&a, explicit),
        Command::Fire(a) => state::fire(&a, explicit),
        Command::Session(SessionCommand::List(a)) => state::session_list(&a),
        Command::Session(SessionCommand::Show(a)) => state::session_show(&a),
        Command::Instance(InstanceCommand::List(a)) => state::instance_list(&a, explicit),
        Command::Instance(InstanceCommand::Show(a)) => state::instance_show(&a, explicit),
        Command::Trust(a) => commands::trust::trust(&a),
        Command::Harness(HarnessCommand::Install(a)) => {
            harness::run(&a.harness, Some(&a.force), explicit)
        }
        Command::Harness(HarnessCommand::Status(a)) => harness::run(&a.harness, None, explicit),
        Command::Harness(HarnessCommand::Hook(a)) => hook::hook(&a, explicit),
        Command::Graph(a) => graph::graph(&a, explicit),
        Command::Info(InfoCommand::Schema) => config::schema(),
        Command::Info(InfoCommand::Rules) => config::rules(),
        Command::Compile(a) => config::compile_cmd(&a),
        Command::Statusline(a) => statusline::statusline(&a),
        Command::Mcp => mcp::serve(explicit),
        Command::Completions(a) => completions(&a),
        Command::Man(a) if a.markdown => {
            agent_harness_adapter_core::cli::write_stdout(man::markdown().as_bytes())
                .map_err(output::stdout_err)?;
            Ok(output::EXIT_OK)
        }
        Command::Man(_) => man::render().map_err(output::stdout_err).and_then(|b| {
            agent_harness_adapter_core::cli::write_stdout(&b).map_err(output::stdout_err)?;
            Ok(output::EXIT_OK)
        }),
    }
}

// sokf-implements: CLI-10_AC-1
/// Write a shell completion script for `shell` to stdout.
fn completions(args: &CompletionsArgs) -> Result<u8> {
    let mut cmd = Cli::command();
    let name = cmd.get_name().to_string();
    // Render into a buffer, not straight to stdout, because `generate` calls
    // `expect()` on its writes, so a closed pipe would abort the process
    // (`panic = "abort"`) instead of returning an error that smllm can
    // classify.
    let mut buf = Vec::new();
    clap_complete::generate(args.shell, &mut cmd, name, &mut buf);
    agent_harness_adapter_core::cli::write_stdout(&buf).map_err(output::stdout_err)?;
    Ok(output::EXIT_OK)
}

/// Helpers for the unit tests. They are in this file, not in a separate
/// file, because the public export leaves out the test-only files and
/// keeps this one.
#[cfg(test)]
mod test_support {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A new, empty temporary directory, unique to each call and process.
    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("smllm-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The number of cases of a property test: `PROPTEST_CASES` when it is
    /// set to a number, which `ProptestConfig::with_cases` would override,
    /// and `n` otherwise.
    pub(crate) fn cases(n: u32) -> proptest::test_runner::Config {
        let cases = std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(n);
        proptest::test_runner::Config::with_cases(cases)
    }
}
