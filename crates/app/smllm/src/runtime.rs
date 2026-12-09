//! The wiring of the loaded configs to the engine, the file store, and the
//! CLI host (STORE-2, MCP-1).

use std::{
    collections::HashMap,
    fs::OpenOptions,
    path::Path,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

use smllm_core::{
    Bind, Engine, ParamValue, Reply,
    host::{Host, Store},
    record::{Instance, Session},
};
use smllm_format::{ConfigFile, Findings, Loaded, MachineSource, Mode, load_configs};

use crate::{
    error::{Error, Result},
    host::{Commands, Files, OsIds},
    paths,
    store::FsStore,
    trust::Trust,
};

/// A loaded config, its engine, and the store.
pub struct Runtime {
    /// Where each loaded machine came from.
    pub sources: Vec<MachineSource>,
    /// The findings of the load. Only a [`Runtime::checked`] load reports
    /// them, and a run's load is saved only when it found nothing.
    pub findings: Findings,
    /// The engine.
    pub engine: Engine,
    /// The store.
    pub store: FsStore,
    /// The config paths, which each new session records.
    pub configs: Vec<String>,
    /// Every file the load read or checked ([`smllm_format::Loaded::inputs`]).
    pub inputs: Vec<std::path::PathBuf>,
}

impl Runtime {
    /// Load `files` to run them.
    pub fn new(files: &[ConfigFile]) -> Result<Self> {
        Self::load(files, Mode::Run)
    }

    /// Load `files` with every check, for `validate`.
    pub fn checked(files: &[ConfigFile]) -> Result<Self> {
        Self::load(files, Mode::Check)
    }

    fn load(files: &[ConfigFile], mode: Mode) -> Result<Self> {
        let Loaded {
            config,
            machines: sources,
            findings,
            inputs,
        } = match mode {
            Mode::Run => crate::load_cache::load(files),
            _ => load_configs(files, mode),
        };
        let machines: HashMap<String, std::path::PathBuf> = sources
            .iter()
            .map(|m| (m.id.clone(), m.state_dir.clone()))
            .collect();
        let store = FsStore::new(paths::user_state_dir()?, machines);
        Ok(Self {
            // The CLI runs only harnesses, so no host fires events (ENG-6).
            engine: Engine::for_harness(config),
            sources,
            findings,
            store,
            configs: files
                .iter()
                .map(|f| smllm_format::system_path_text(&f.path))
                .collect(),
            inputs,
        })
    }

    /// The configs found from `cwd` (or `--config`).
    pub fn lookup(explicit: Option<&Path>, cwd: &Path) -> Result<Self> {
        Self::new(&paths::lookup(explicit, cwd)?)
    }

    /// The configs bound to session `key` when it was created (STORE-2), or
    /// none when the session is unknown.
    // sokf-implements: STORE-2_AC-1
    pub fn for_session(key: &str) -> Result<Self> {
        let session = FsStore::user()?.session(key).ok().flatten();
        Self::bound(session.as_ref())
    }

    /// The configs that `session` was bound to, or none without a session.
    pub fn bound(session: Option<&Session>) -> Result<Self> {
        Self::new(&paths::recorded(session.map_or(&[], |s| &s.configs[..])))
    }

    /// The runtime of a call, loaded now: see [`Runtime::call_configs`].
    pub fn for_call(key: Option<&str>, explicit: Option<&Path>, cwd: &Path) -> Result<Self> {
        Self::new(&Self::call_configs(key, explicit, cwd)?)
    }

    /// The config files of a call: those recorded on session `key` (none
    /// when it is unknown), or for a keyless call those found from `cwd` (or
    /// `--config`).
    // sokf-implements: STORE-2_AC-1
    pub fn call_configs(
        key: Option<&str>,
        explicit: Option<&Path>,
        cwd: &Path,
    ) -> Result<Vec<ConfigFile>> {
        match key {
            Some(k) => {
                let session = FsStore::user()?.session(k).ok().flatten();
                Ok(paths::recorded(
                    session.as_ref().map_or(&[], |s| &s.configs[..]),
                ))
            }
            None => paths::lookup(explicit, cwd),
        }
    }

    /// Fire `event` for session `key`. Without a key, an `enter` binds a new
    /// session to `harness` at `cwd` (AGT-3).
    pub fn fire(
        &mut self,
        harness: &str,
        key: Option<&str>,
        event: &str,
        params: &[(String, ParamValue)],
        cwd: &Path,
    ) -> Result<Reply> {
        let cwd = smllm_format::system_path_text(cwd);
        let trust = self.trust(key, &cwd)?;
        let configs = self.configs.clone();
        let bind = Bind {
            harness,
            host_session: None,
            cwd: &cwd,
            configs: &configs,
        };
        Ok(self.with_key(key, &trust, |e, h| e.fire(h, key, event, params, &bind))??)
    }

    /// A tool call (WASM-1): a view without an event, else a fire. An
    /// `enter` without a key binds a new session to `harness` at `cwd`.
    pub fn call(
        &mut self,
        harness: &str,
        key: Option<&str>,
        event: Option<&str>,
        params: &[(String, ParamValue)],
        cwd: &Path,
    ) -> Result<Reply> {
        let cwd = smllm_format::system_path_text(cwd);
        let trust = self.trust(key, &cwd)?;
        let configs = self.configs.clone();
        let bind = Bind {
            harness,
            host_session: None,
            cwd: &cwd,
            configs: &configs,
        };
        Ok(self.with_key(key, &trust, |e, h| e.call(h, key, event, params, &bind))??)
    }

    /// Every readable instance of the loaded machines, in config order.
    pub fn all_instances(&mut self) -> Result<Vec<Instance>> {
        let mut all = Vec::new();
        for s in &self.sources {
            all.extend(self.store.instances(&s.id)?);
        }
        Ok(all)
    }

    /// The trusted folders of the call's session (`CLI-16`). For a known
    /// `key`, they are those of the stored session. Otherwise, they are those
    /// of the session bound by a keyless `enter`, with the working folder `cwd`
    /// and the loaded configs. The store can't give that session, because a
    /// keyless `enter` runs entry actions before the engine saves its session.
    /// Either way, the trust includes the folder of each loaded machine file.
    /// For a call with a key, the runtime has loaded the session's own
    /// configs, so the loaded machines are the session's.
    // sokf-implements: CLI-16_AC-6
    fn trust(&mut self, key: Option<&str>, cwd: &str) -> Result<Trust> {
        // If the file of trusted folders is damaged, only the folders recorded
        // in it lose their trust, so that every call that runs no command
        // goes on.
        let recorded = self.store.trusted().map_err(|e| e.to_string());
        let machines: Vec<_> = self.sources.iter().map(|m| m.file.clone()).collect();
        let session = match key {
            Some(k) => self.store.session(k)?,
            None => None,
        };
        Ok(match &session {
            Some(s) => Trust::new(&s.cwd, &s.configs, &machines, recorded),
            None => Trust::new(cwd, &self.configs, &machines, recorded),
        })
    }

    /// Run `f` with the engine and a CLI host that trusts no folder, for a
    /// call that runs no command and admits no directory, such as a view or
    /// a stop.
    pub fn with<R>(&mut self, f: impl FnOnce(&Engine, &mut Host<'_>) -> R) -> R {
        self.with_trust(&Trust::default(), f)
    }

    /// Run `f` with the engine and a CLI host that runs commands and admits
    /// directories only in the folders trusted by `trust`.
    fn with_trust<R>(&mut self, trust: &Trust, f: impl FnOnce(&Engine, &mut Host<'_>) -> R) -> R {
        let (mut guards, mut actions, mut ids) =
            (Commands::new(trust), Commands::new(trust), OsIds);
        let mut host = Host {
            store: &mut self.store,
            guards: &mut guards,
            actions: &mut actions,
            source: &Files,
            matcher: &Files,
            clock: &Files,
            ids: &mut ids,
            dirs: Some(trust),
        };
        f(&self.engine, &mut host)
    }

    /// Run `f` as [`Runtime::with`] does, while this process holds the lock
    /// of session `key`, so that the calls of one session run one after
    /// another, even in different processes (`STORE-4`).
    // sokf-implements: STORE-4_AC-2
    pub fn with_session<R>(
        &mut self,
        key: &str,
        f: impl FnOnce(&Engine, &mut Host<'_>) -> R,
    ) -> Result<R> {
        with_session_lock(key, || self.with(f))
    }

    /// Run `f` with the engine and a CLI host that trusts `trust`, while
    /// this process holds the lock of session `key`, or without a lock for a
    /// call without a key, which creates a session whose key no other call
    /// has yet.
    fn with_key<R>(
        &mut self,
        key: Option<&str>,
        trust: &Trust,
        f: impl FnOnce(&Engine, &mut Host<'_>) -> R,
    ) -> Result<R> {
        match key {
            Some(k) => with_session_lock(k, || self.with_trust(trust, f)),
            None => Ok(self.with_trust(trust, f)),
        }
    }

    /// Bind a harness session, and return the entry block of the session's
    /// place. `key` is the key of the session already bound to
    /// `host_session`, whose lock the bind holds, or none for a bind that
    /// creates a session.
    pub fn bind(
        &mut self,
        key: Option<&str>,
        harness: &str,
        host_session: Option<&str>,
        cwd: &str,
    ) -> Result<Reply> {
        let configs = self.configs.clone();
        let b = Bind {
            harness,
            host_session,
            cwd,
            configs: &configs,
        };
        Ok(self.with_key(key, &Trust::default(), |e, h| e.bind(h, &b))??)
    }
}

/// The longest key that gets a lock file: 255 bytes, the longest file name
/// allowed by common file systems, less `.lock`.
const MAX_LOCKED_KEY: usize = 250;

/// Run `f` while this process holds the lock of session `key` in the user
/// state folder (`STORE-4`), for a caller that reads the session itself, as
/// the stop hooks do before they call the engine.
// sokf-implements: STORE-4_AC-2
pub fn with_session_lock<R>(key: &str, f: impl FnOnce() -> R) -> Result<R> {
    locked(&paths::user_state_dir()?, key, f)
}

/// The sessions whose lock a thread of this process holds. On a local file
/// system `File::lock` also excludes the other threads of the process, but
/// on NFS the system emulates it with `fcntl` locks, which belong to the
/// process, so a thread first waits until no other thread of the process has
/// its session in this list.
static HELD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Signalled each time a thread removes its session from [`HELD`].
static RELEASED: Condvar = Condvar::new();

/// A session that this thread holds in [`HELD`] until the value drops.
struct Held<'a>(&'a str);

impl Held<'_> {
    fn list() -> MutexGuard<'static, Vec<String>> {
        HELD.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        Self::list().retain(|k| k != self.0);
        RELEASED.notify_all();
    }
}

/// Wait until no other thread of this process holds session `key`, and hold
/// it.
fn hold(key: &str) -> Held<'_> {
    let mut list = Held::list();
    while list.iter().any(|k| k == key) {
        list = RELEASED.wait(list).unwrap_or_else(PoisonError::into_inner);
    }
    list.push(key.to_string());
    Held(key)
}

/// Run `f` while this thread holds session `key` in [`HELD`] and this
/// process holds an exclusive lock on `sessions/<KEY>.lock` in `user`, the
/// user state folder. Closing the file when `f` returns ends the lock, and
/// so does the end of the process.
///
/// Only the key of a stored session gets a lock: a key of up to
/// [`MAX_LOCKED_KEY`] ASCII letters, digits, and hyphens whose
/// `sessions/<KEY>.json` exists. The store keeps such a key unchanged in its
/// file names. For any other key, `f` runs without a lock or a lock file,
/// and the call fails as an unknown session. Only a call without a key
/// creates a session, so no session appears between the check and the lock.
fn locked<R>(user: &Path, key: &str, f: impl FnOnce() -> R) -> Result<R> {
    let dir = user.join("sessions");
    let plain = !key.is_empty()
        && key.len() <= MAX_LOCKED_KEY
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !plain || !dir.join(format!("{key}.json")).is_file() {
        return Ok(f());
    }
    let held = hold(key);
    let path = dir.join(format!("{key}.lock"));
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| Error::io(&path, e))?;
    lock.lock().map_err(|e| Error::io(&path, e))?;
    let out = f();
    drop(lock);
    drop(held);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::mpsc, thread, time::Duration};

    use super::*;

    /// A temporary user state folder with a session file for each key.
    fn user_with(name: &str, keys: &[&str]) -> std::path::PathBuf {
        let d = crate::test_support::temp_dir(name);
        fs::create_dir_all(d.join("sessions")).unwrap();
        for k in keys {
            fs::write(d.join(format!("sessions/{k}.json")), "{}").unwrap();
        }
        d
    }

    /// Lock session `key` in `user` in a new thread, and send on the
    /// returned channel once the thread holds the lock.
    fn lock_in_thread(user: &Path, key: &'static str) -> mpsc::Receiver<()> {
        let (tx, rx) = mpsc::channel();
        let user = user.to_path_buf();
        thread::spawn(move || locked(&user, key, || tx.send(()).unwrap()).unwrap());
        rx
    }

    // sokf-tests: STORE-4_AC-2
    #[test]
    fn a_call_waits_for_the_lock_of_its_session_only() {
        let d = user_with("session-lock", &["sm-aaaaaa", "sm-bbbbbb"]);
        let (release, wait) = mpsc::channel::<()>();
        let (held, is_held) = mpsc::channel();
        let first = thread::spawn({
            let d = d.clone();
            move || {
                locked(&d, "sm-aaaaaa", || {
                    held.send(()).unwrap();
                    wait.recv().unwrap();
                })
                .unwrap();
            }
        });
        is_held.recv().unwrap();
        // A second call of the same session waits while the first runs.
        let same = lock_in_thread(&d, "sm-aaaaaa");
        assert_eq!(
            same.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        // A call of another session doesn't wait.
        let other = lock_in_thread(&d, "sm-bbbbbb");
        other.recv_timeout(Duration::from_secs(10)).unwrap();
        // The second call runs after the first ends.
        release.send(()).unwrap();
        first.join().unwrap();
        same.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(d.join("sessions/sm-aaaaaa.lock").is_file());
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_key_that_no_session_can_have_takes_no_lock() {
        let long = "a".repeat(MAX_LOCKED_KEY + 1);
        let d = user_with("session-lock-key", &["sm_a"]);
        for key in ["", "sm_a", "../x", long.as_str(), "sm-cccccc", "nul"] {
            assert_eq!(locked(&d, key, || 7).unwrap(), 7, "{key}");
        }
        let names: Vec<_> = fs::read_dir(d.join("sessions"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().ends_with(".lock"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
        fs::remove_dir_all(&d).ok();
    }
}
