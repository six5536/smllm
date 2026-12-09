//! The output on stdout: text or one JSON object, and findings as a report
//! (CLI conventions).

use std::path::Path;

pub use agent_harness_adapter_core::cli::{EXIT_ERRORS, EXIT_OK};
use agent_harness_adapter_core::{
    cli::{json_line, write_stdout},
    report::Report,
};
use serde::Serialize;
use smllm_format::Findings;

use crate::error::{Error, Result};

/// A stdout write failure.
pub fn stdout_err(e: std::io::Error) -> Error {
    Error::io(Path::new("<stdout>"), e)
}

/// Print text as is.
pub fn text(s: &str) -> Result<()> {
    write_stdout(s.as_bytes()).map_err(stdout_err)
}

/// Print an engine reply: as JSON with `json`, else as its text.
pub fn reply(reply: &smllm_core::Reply, json: bool) -> Result<()> {
    if json {
        self::json(reply)
    } else {
        text(&reply.text)
    }
}

/// Print one JSON object and a newline.
pub fn json(v: &impl Serialize) -> Result<()> {
    let buf = json_line(v).map_err(|e| Error::msg(e.to_string()))?;
    write_stdout(&buf).map_err(stdout_err)
}

/// A path relative to the working directory when the path is below it, with
/// `/` on every platform.
// sokf-implements: CLI-15_AC-1
pub fn shown(path: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    smllm_format::path_text(path.strip_prefix(&cwd).unwrap_or(path))
}

/// The findings of smllm-format as a report, with each file shown relative
/// to the working directory.
pub fn report(findings: &Findings) -> Report {
    findings.report(shown)
}
