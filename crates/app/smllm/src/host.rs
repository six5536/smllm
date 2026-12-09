//! The CLI host: command guards and actions (CLI-11), prompt files, regex
//! patterns, JSON checks, the clock, and randomness. The commands run only
//! in the trusted folders of [`crate::trust`].

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use smllm_core::{
    host::{Action, Call, Clock, Guard, Ids, InstructionSource, Matcher, Outcome},
    model::Value,
};
use wait_timeout::ChildExt as _;

use crate::trust::Trust;

/// The default of `timeoutSecs` (CLI-11).
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;
/// The characters of the output's tail that the trace keeps.
const TAIL_CHARS: usize = 400;
/// The bytes of output buffered while a command runs, enough for
/// [`TAIL_CHARS`] characters of any UTF-8 text.
const KEPT_BYTES: usize = TAIL_CHARS * 4 + 4096;

/// Runs `command` guards and actions in the folders trusted by `trust`.
#[derive(Debug, Clone, Copy)]
pub struct Commands<'a> {
    trust: &'a Trust,
}

impl<'a> Commands<'a> {
    /// A command host that runs a command only in a folder trusted by
    /// `trust`.
    pub fn new(trust: &'a Trust) -> Self {
        Self { trust }
    }
}

/// The last `TAIL_CHARS` of `text`, on one line.
fn tail(text: &str) -> String {
    let t = text.trim();
    let start = t.char_indices().rev().nth(TAIL_CHARS).map_or(0, |(i, _)| i);
    let s = &t[start..];
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 { format!("…{s}") } else { s }
}

/// Run a `command` call (CLI-11). The system shell runs a `run` string, and
/// a `run` list runs directly as a program and its arguments. The command
/// gets the call's variables only in its environment, has a timeout, and
/// passes when it exits with code 0.
// sokf-implements: CLI-11_AC-1
// sokf-implements: CLI-11_AC-3
pub fn run_command(call: &Call<'_>, trust: &Trust) -> Outcome {
    let mut cmd = match call.params.get("run") {
        Some(Value::Str(s)) => shell(s),
        // sokf-implements: CLI-11_AC-2
        Some(Value::List(argv)) if !argv.is_empty() => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
        _ => {
            return Outcome {
                ok: false,
                detail: "no run param".into(),
            };
        }
    };
    // A relative `cwd` resolves against the instance's working directory.
    // Each run checks that the command's folder is trusted, because a `cwd`
    // such as `../other` can lead out of the instance's directory, and the
    // user can remove a folder's trust at any time.
    // sokf-implements: CLI-11_AC-6
    let dir = match call.params.get("cwd").and_then(Value::as_str) {
        Some(c) => Path::new(call.cwd).join(c),
        None => PathBuf::from(call.cwd),
    };
    // sokf-implements: CLI-11_AC-8
    match trust.check(&dir) {
        Ok(d) => cmd.current_dir(d),
        Err(detail) => return Outcome { ok: false, detail },
    };
    cmd.envs(call.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    // A new process group for the command, so that a timeout also kills the
    // processes that the command started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let secs = call
        .params
        .get("timeoutSecs")
        .and_then(Value::as_int)
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(DEFAULT_TIMEOUT_SECS);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Outcome {
                ok: false,
                detail: format!("could not start: {e}"),
            };
        }
    };
    // Drain both pipes on threads, so that a command with much output can't
    // fill a pipe and stall before the timeout. The threads collect the
    // output as it arrives, because a background process that the command
    // left running keeps the pipes open, and must not keep smllm waiting
    // after the command itself exits (CLI-11). Only the tail is kept, and
    // after the command is done the readers stop at their next read, so
    // such a process can't grow smllm's memory.
    let collected = Arc::new(Mutex::new(Vec::new()));
    let done = Arc::new(AtomicBool::new(false));
    // Each reader keeps a sender until it ends, so the channel disconnects
    // when both readers have reached end-of-file.
    let (reading, all_read) = mpsc::channel::<()>();
    let drain = |r: Option<Box<dyn Read + Send>>| {
        let sink = Arc::clone(&collected);
        let done = Arc::clone(&done);
        let reading = reading.clone();
        std::thread::spawn(move || {
            let _reading = reading;
            let Some(mut r) = r else { return };
            let mut buf = [0u8; 4096];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 || done.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(mut v) = sink.lock() {
                    v.extend_from_slice(&buf[..n]);
                    let over = v.len().saturating_sub(KEPT_BYTES);
                    v.drain(..over);
                }
            }
        })
    };
    drain(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    drain(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    drop(reading);
    let waited = child.wait_timeout(Duration::from_secs(secs));
    let status = match waited {
        Ok(Some(s)) => s,
        Ok(None) => {
            done.store(true, Ordering::Relaxed);
            kill_tree(&mut child);
            return Outcome {
                ok: false,
                detail: format!("timed out after {secs}s"),
            };
        }
        Err(e) => {
            done.store(true, Ordering::Relaxed);
            return Outcome {
                ok: false,
                detail: format!("wait failed: {e}"),
            };
        }
    };
    if status.success() {
        // A pass shows no output (CLI-11).
        done.store(true, Ordering::Relaxed);
        return Outcome {
            ok: true,
            detail: String::new(),
        };
    }
    // Give the readers a short time to reach end-of-file, then take the
    // output that arrived.
    let _ = all_read.recv_timeout(Duration::from_millis(200));
    done.store(true, Ordering::Relaxed);
    let text = collected
        .lock()
        .map(|v| String::from_utf8_lossy(&v).into_owned())
        .unwrap_or_default();
    let t = tail(&text);
    let code = status.code().map_or_else(
        || "killed by a signal".to_string(),
        |c| format!("exited {c}"),
    );
    Outcome {
        ok: false,
        detail: if t.is_empty() {
            code
        } else {
            format!("{code}: {t}")
        },
    }
}

/// The system shell running `script`: `sh -c` (CLI-11).
#[cfg(not(windows))]
fn shell(script: &str) -> Command {
    let mut c = Command::new("sh");
    c.args(["-c", script]);
    c
}

/// The system shell running `script`: `cmd /C`, with the script passed as
/// it is. Through `args`, std would quote the script for the MSVC runtime
/// (`"` → `\"`), which `cmd` never undoes, so every quote in the script
/// would change.
#[cfg(windows)]
fn shell(script: &str) -> Command {
    use std::os::windows::process::CommandExt as _;
    let mut c = Command::new("cmd");
    c.arg("/C").raw_arg(script);
    c
}

/// Kill a timed-out command and, on Unix, its whole process group.
// sokf-implements: CLI-11_AC-3
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    kill_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

/// Signal the child's process group with `kill -s KILL -- -<pgid>`, only
/// while the group is certainly the child's (D3-1). While the child isn't
/// reaped, the system can't have reused its pid, which is also its group
/// id (`process_group(0)`). A pid ≤ 1 would make `-<pid>` mean every
/// process. Without `--`, procps `kill` reads `-<pid>` as an option and
/// signals `-<first digit>`, such as `-1`, which means every process.
#[cfg(unix)]
fn kill_group(child: &mut std::process::Child) {
    let pid = child.id();
    if pid <= 1 || !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    // A missing `kill` is a spawn error, after which the caller's
    // `child.kill()` still kills the child.
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

impl Guard for Commands<'_> {
    fn supports(&self, kind: &str) -> bool {
        kind == "command"
    }
    fn check(&mut self, call: &Call<'_>) -> Outcome {
        run_command(call, self.trust)
    }
}

// sokf-implements: CLI-11_AC-5
impl Action for Commands<'_> {
    fn supports(&self, kind: &str) -> bool {
        kind == "command"
    }
    fn run(&mut self, call: &Call<'_>) -> Outcome {
        run_command(call, self.trust)
    }
}

/// Prompt files from disk, read at request time through the loader's
/// source (ENG-4, FMT-11), and the host's regex patterns, JSON checks, and
/// clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct Files;

impl InstructionSource for Files {
    fn read(&self, file: &str) -> Result<Option<String>, String> {
        smllm_format::FileSource.read(file)
    }
}

impl Matcher for Files {
    // sokf-implements: AGT-3_AC-10
    /// The errors of `value` against the bundled `schema`, with
    /// `jsonschema`, which fetches no schema from the network or a file.
    /// A value or a schema that can't be read refuses the value, so that no
    /// value passes unchecked.
    fn check_json(&self, schema: &str, value: &str) -> Option<Vec<String>> {
        let validator = match json_validator(schema) {
            Ok(v) => v,
            Err(e) => return Some(vec![e]),
        };
        let value: serde_json::Value = match serde_json::from_str(value) {
            Ok(v) => v,
            Err(e) => {
                return Some(vec![format!(
                    "smllm can't check the value against the schema: {e}"
                )]);
            }
        };
        Some(
            validator
                .iter_errors(&value)
                .map(|e| match e.instance_path().to_string() {
                    p if p.is_empty() => format!("at the root: {e}"),
                    p => format!("at {p}: {e}"),
                })
                .collect(),
        )
    }

    fn checks_json(&self) -> bool {
        true
    }

    fn is_match(&self, pattern: &str, value: &str) -> Result<bool, String> {
        regex::Regex::new(pattern)
            .map(|r| r.is_match(value))
            .map_err(|e| e.to_string())
    }
}

impl Clock for Files {
    fn now_ms(&self) -> u64 {
        fixed_now().unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64)
        })
    }
}

// sokf-implements: DOC-1_AC-7
/// In a debug build, the time that `SMLLM_NOW` fixes, in seconds since the
/// Unix epoch, so that the example test of the documentation sees the same
/// times on every run. A release build ignores the variable.
fn fixed_now() -> Option<u64> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let secs: u64 = std::env::var("SMLLM_NOW").ok()?.parse().ok()?;
    secs.checked_mul(1000)
}

/// The validator of a bundled JSON Schema, which treats `format` as an
/// annotation, as both drafts do by default, or the reason why smllm can't
/// use the schema. The check of a value and `smllm validate` both use it.
pub(crate) fn json_validator(schema: &str) -> Result<jsonschema::Validator, String> {
    let schema: serde_json::Value =
        serde_json::from_str(schema).map_err(|e| format!("smllm can't use the schema: {e}"))?;
    jsonschema::options()
        .should_validate_formats(false)
        .build(&schema)
        .map_err(|e| format!("smllm can't use the schema: {e}"))
}

/// OS randomness, or in a debug build a sequence fixed by `SMLLM_SEED`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsIds;

impl Ids for OsIds {
    fn random(&mut self) -> u64 {
        seeded().unwrap_or_else(|| {
            getrandom::u64()
                .unwrap_or_else(|_| Files.now_ms() ^ u64::from(std::process::id()) << 32)
        })
    }
}

/// The next draw of the sequence that `SMLLM_SEED` fixes, in a debug build.
/// Each draw depends on the seed, the command's arguments, and the number of
/// draws before it, so that the example test of the documentation sees the
/// same session keys and instance IDs on every run, and two commands don't
/// draw the same ID. A release build ignores the variable.
// sokf-implements: DOC-1_AC-4
fn seeded() -> Option<u64> {
    static DRAWS: AtomicU64 = AtomicU64::new(0);
    if !cfg!(debug_assertions) {
        return None;
    }
    let seed: u64 = std::env::var("SMLLM_SEED").ok()?.parse().ok()?;
    // FNV-1a over the arguments.
    let mut args = 0xCBF2_9CE4_8422_2325_u64;
    for arg in std::env::args_os().skip(1) {
        for b in arg.as_encoded_bytes().iter().chain(&[0]) {
            args = (args ^ u64::from(*b)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    Some(draw(seed ^ args, DRAWS.fetch_add(1, Ordering::Relaxed)))
}

/// Draw `n` of the sequence that `start` begins: SplitMix64, whose steps are
/// distinct for distinct `n` and whose mix is a bijection, so the draws of one
/// sequence never repeat.
fn draw(start: u64, n: u64) -> u64 {
    let mut z = start.wrapping_add(n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: DOC_P-1
    proptest::proptest! {
        #![proptest_config(crate::test_support::cases(512))]
        #[test]
        fn the_draws_of_one_run_never_repeat(start: u64, a in 0..u64::MAX / 2, b in 0..u64::MAX / 2) {
            proptest::prop_assume!(a != b);
            proptest::prop_assert_ne!(draw(start, a), draw(start, b));
        }
    }
    use smllm_core::SmallMap;

    /// The temporary folder, in which the calls of the tests run.
    static TMP: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| std::env::temp_dir().to_string_lossy().into_owned());

    fn call<'a>(params: &'a SmallMap<Value>, env: &'a [(String, String)]) -> Call<'a> {
        Call {
            machine: "m",
            kind: "command",
            params,
            env,
            cwd: &TMP,
        }
    }

    /// The trust of a session in the temporary folder.
    fn trust() -> Trust {
        Trust::new(&TMP, &[], &[], Ok(Vec::new()))
    }

    #[cfg(unix)]
    #[test]
    fn shell_exec_env_timeout_and_failure() {
        let env = vec![("SMLLM_REF".to_string(), "GH-1".to_string())];
        let mut p = SmallMap::new();
        p.insert("run", Value::Str("test \"$SMLLM_REF\" = GH-1".into()));
        assert!(run_command(&call(&p, &env), &trust()).ok);
        p.insert("run", Value::Str("echo boom >&2; exit 3".into()));
        let o = run_command(&call(&p, &env), &trust());
        assert_eq!(o.detail, "exited 3: boom");
        p.insert("run", Value::List(vec!["true".into()]));
        assert!(run_command(&call(&p, &env), &trust()).ok);
        p.insert(
            "run",
            Value::List(vec!["definitely-not-a-command-xyz".into()]),
        );
        assert!(
            run_command(&call(&p, &env), &trust())
                .detail
                .starts_with("could not start")
        );
        // A megabyte of output is buffered only as its tail.
        p.insert(
            "run",
            Value::Str("head -c 1000000 /dev/zero | tr '\\0' x; echo END; exit 4".into()),
        );
        let o = run_command(&call(&p, &env), &trust());
        assert!(
            o.detail.starts_with("exited 4: …x") && o.detail.ends_with("xEND"),
            "{}",
            &o.detail[..40]
        );
        // A background process that keeps the pipes open doesn't delay the
        // result, and a pass waits for no output at all.
        p.insert("run", Value::Str("sleep 5 & exit 0".into()));
        let t0 = std::time::Instant::now();
        assert!(run_command(&call(&p, &env), &trust()).ok);
        assert!(t0.elapsed() < std::time::Duration::from_millis(150));
        p.insert("run", Value::Str("sleep 5 & echo late; exit 2".into()));
        let t0 = std::time::Instant::now();
        assert_eq!(
            run_command(&call(&p, &env), &trust()).detail,
            "exited 2: late"
        );
        assert!(t0.elapsed() < std::time::Duration::from_secs(3));
        p.insert("run", Value::Str("sleep 5".into()));
        p.insert("timeoutSecs", Value::Int(1));
        assert_eq!(
            run_command(&call(&p, &env), &trust()).detail,
            "timed out after 1s"
        );
        let empty = SmallMap::new();
        assert!(!run_command(&call(&empty, &env), &trust()).ok);
        let t = trust();
        let mut c = Commands::new(&t);
        assert!(Guard::supports(&c, "command") && !Action::supports(&c, "x"));
        let mut p = SmallMap::new();
        p.insert("run", Value::Str("pwd".into()));
        p.insert("cwd", Value::Str(".".into()));
        assert!(Action::run(&mut c, &call(&p, &env)).ok);
        assert!(Guard::check(&mut c, &call(&p, &env)).ok);
    }

    // The Windows version of the test above: `cmd /C` gets the script as
    // written, quotes included (F24), with the environment, a failure, and a
    // timeout.
    // sokf-tests: CLI-11_AC-1
    // sokf-tests: CLI-11_AC-3
    #[cfg(windows)]
    #[test]
    fn cmd_exec_env_quotes_timeout_and_failure() {
        let env = vec![("SMLLM_REF".to_string(), "GH-1".to_string())];
        let mut p = SmallMap::new();
        p.insert(
            "run",
            Value::Str("if \"%SMLLM_REF%\"==\"GH-1\" (exit 0) else (exit 1)".into()),
        );
        assert!(run_command(&call(&p, &env), &trust()).ok);
        p.insert("run", Value::Str("echo \"two words\" 1>&2 & exit 3".into()));
        assert_eq!(
            run_command(&call(&p, &env), &trust()).detail,
            "exited 3: \"two words\""
        );
        p.insert("run", Value::Str("ping -n 6 127.0.0.1 >nul".into()));
        p.insert("timeoutSecs", Value::Int(1));
        assert_eq!(
            run_command(&call(&p, &env), &trust()).detail,
            "timed out after 1s"
        );
    }

    // A timeout kills the command's whole process group, and nothing else:
    // this test process survives, and so does the sleep started beside it
    // (D3-1).
    // sokf-tests: CLI-11_AC-3
    #[cfg(target_os = "linux")]
    #[test]
    fn a_timeout_kills_the_group_and_nothing_else() {
        let alive = |pid: &str| {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
                s.rsplit(')')
                    .next()
                    .is_some_and(|r| !r.trim_start().starts_with('Z'))
            })
        };
        let dir = crate::test_support::temp_dir("kill");
        let pidfile = dir.join("pid");
        let mut bystander = Command::new("sleep").arg("30").spawn().unwrap();
        let mut p = SmallMap::new();
        p.insert(
            "run",
            Value::Str(format!(
                "sleep 30 & echo $! > '{}'; wait",
                pidfile.display()
            )),
        );
        p.insert("timeoutSecs", Value::Int(1));
        assert_eq!(
            run_command(&call(&p, &[]), &trust()).detail,
            "timed out after 1s"
        );
        let grandchild = std::fs::read_to_string(&pidfile).unwrap();
        let grandchild = grandchild.trim();
        let t0 = std::time::Instant::now();
        while alive(grandchild) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(grandchild), "the group's sleep survived");
        assert!(matches!(bystander.try_wait(), Ok(None)), "a bystander died");
        let _ = bystander.kill();
        let _ = bystander.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A command runs in its `cwd`, resolved against the instance's directory,
    // or without a `cwd` in that directory, and only in a trusted folder. The
    // scripted session of `tests/it/trust.rs` checks the same on every
    // platform.
    // sokf-tests: CLI-11_AC-6
    // sokf-tests: CLI-11_AC-8
    // Unix only: the command is `pwd`, which Windows' `cmd` doesn't have.
    #[cfg(unix)]
    #[test]
    fn a_command_runs_in_the_instances_directory_only_when_trusted() {
        let d = crate::test_support::temp_dir("trust-cmd");
        std::fs::create_dir_all(d.join("wt/sub")).unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        let wt = smllm_format::system_path_text(&d.join("wt"));
        let t = Trust::new(&wt, &[], &[], Ok(Vec::new()));
        let mut p = SmallMap::new();
        p.insert("run", Value::Str("pwd > here.txt".into()));
        let mut c = call(&p, &[]);
        c.cwd = &wt;
        assert!(run_command(&c, &t).ok);
        assert!(d.join("wt/here.txt").is_file());
        p.insert("cwd", Value::Str("sub".into()));
        let mut c = call(&p, &[]);
        c.cwd = &wt;
        assert!(run_command(&c, &t).ok);
        assert!(d.join("wt/sub/here.txt").is_file());
        p.insert("cwd", Value::Str("../other".into()));
        let mut c = call(&p, &[]);
        c.cwd = &wt;
        let o = run_command(&c, &t);
        assert!(
            !o.ok && o.detail.contains("is not a trusted folder"),
            "{o:?}"
        );
        assert!(!d.join("other/here.txt").exists());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn tails_are_short_single_lines() {
        assert_eq!(tail(" a\nb \n"), "a b");
        let long = "x".repeat(1000);
        let t = tail(&long);
        assert!(t.starts_with('…') && t.chars().count() <= TAIL_CHARS + 2);
    }

    #[test]
    fn files_patterns_clock_ids() {
        assert_eq!(Files.read("/definitely/not/here").unwrap(), None);
        // Unreadable as text on every OS (Windows reads "/" without error).
        let bad = std::env::temp_dir().join(format!("smllm-not-utf8-{}", std::process::id()));
        std::fs::write(&bad, [0xFF, 0xFE, 0xFD]).unwrap();
        assert!(Files.read(bad.to_str().unwrap()).is_err());
        let _ = std::fs::remove_file(&bad);
        assert!(Files.is_match("^GH-\\d+$", "GH-12").unwrap());
        assert!(!Files.is_match("^GH-\\d+$", "x").unwrap());
        assert!(Files.is_match("(", "x").is_err());
        assert!(Files.now_ms() > 0);
        let mut ids = OsIds;
        assert_ne!(ids.random(), ids.random());
    }
}
