//! The MCP server's loaded configs, kept between calls (`MCP-1`) in a pool
//! of idle runtimes for each list of config files, so that calls in
//! parallel never share a runtime (`MCP-1_AC-7`). Each call that takes an
//! idle runtime checks the files that a load depended on, the way git
//! checks its index ("racy git"). The cache reads a file whose size or
//! modification time changed, and compares it with the bytes kept after
//! the load. It looks again for a file that was missing. Any difference makes the call load
//! the configs again. A file whose time isn't clearly older than the load
//! might have changed after the load read it, even within the same
//! timestamp tick, so the cache keeps no bytes for it, and the next call
//! loads again. The cache trusts every other file without reading it, so
//! after a tick a call reads no config file.

use std::{
    fs,
    ops::{Deref, DerefMut},
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use smllm_format::ConfigFile;

use crate::{error::Result, runtime::Runtime};

/// How much older than the load a file's time must be for the cache to
/// trust the file without reading it. The margin allows for a file system
/// clock that differs from the process's, as on a VM or a network share,
/// and for a coarse timestamp.
const RACY: Duration = Duration::from_secs(2);

/// The most idle runtimes that the cache keeps for one list of config
/// files: enough for a coordinator and a few workers, without keeping every
/// runtime loaded for a burst of calls.
const IDLE: usize = 4;

/// What a load saw of one input file.
struct Seen {
    path: PathBuf,
    /// `None` when the file was missing. The bytes are `None` when the file
    /// was too recent to tell whether the load read these bytes.
    file: Option<(SystemTime, u64, Option<Vec<u8>>)>,
}

impl Seen {
    /// The file after a load that started at `built`. The bytes are read
    /// before the time, so a save after the read gives the file a recent
    /// time, and the cache keeps no bytes for it.
    fn after(path: PathBuf, built: SystemTime) -> Self {
        let bytes = fs::read(&path).ok();
        let file = fs::metadata(&path).ok().and_then(|m| {
            let t = m.modified().ok()?;
            let bytes = if t + RACY >= built { None } else { bytes };
            Some((t, m.len(), bytes))
        });
        Self { path, file }
    }

    /// Whether the file is as the load saw it.
    // sokf-implements: MCP-1_AC-4
    fn unchanged(&mut self, built: SystemTime) -> bool {
        let meta = fs::metadata(&self.path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        match (&mut self.file, meta) {
            (None, None) => true,
            (Some((time, len, bytes)), Some((t, l))) => {
                // The load might have read bytes other than any that the
                // cache kept.
                let Some(bytes) = bytes else {
                    return false;
                };
                let racy = t + RACY >= built;
                if (t, l) == (*time, *len) && !racy {
                    return true;
                }
                // Changed stamp, or too recent to trust: compare the bytes.
                match fs::read(&self.path) {
                    Ok(now) if now == *bytes => {
                        (*time, *len) = (t, l);
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }
}

/// A loaded runtime, with what its load saw of each input.
struct Cached {
    inputs: Vec<Seen>,
    built: SystemTime,
    runtime: Runtime,
}

impl Cached {
    /// Load `files` now.
    fn load(files: &[ConfigFile]) -> Result<Self> {
        // The time is taken before the load reads any file, so that a later
        // call never trusts a file written during the load without reading
        // it.
        let built = SystemTime::now();
        let runtime = Runtime::new(files)?;
        let mut inputs: Vec<Seen> = Vec::new();
        for p in &runtime.inputs {
            if !inputs.iter().any(|s| &s.path == p) {
                inputs.push(Seen::after(p.clone(), built));
            }
        }
        Ok(Self {
            inputs,
            built,
            runtime,
        })
    }

    /// Whether every input is as the load saw it.
    fn current(&mut self) -> bool {
        let built = self.built;
        self.inputs.iter_mut().all(|s| s.unchanged(built))
    }
}

/// The idle runtimes of one list of config files, in the order in which
/// they came back.
struct Pool {
    configs: Vec<PathBuf>,
    idle: Vec<Cached>,
}

/// Idle runtimes by the config files they came from.
#[derive(Default)]
pub struct ConfigCache {
    /// Locked only to take or give back a runtime, never while a call checks,
    /// loads, or runs one.
    pools: Mutex<Vec<Pool>>,
}

impl ConfigCache {
    /// Lend a runtime for `files`: the most recently given back idle one
    /// when none of its inputs changed, else a fresh load. The runtime goes
    /// back to the pool when the [`Lent`] is dropped.
    // sokf-implements: MCP-1_AC-7
    pub fn lend(&self, files: &[ConfigFile]) -> Result<Lent<'_>> {
        let configs: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
        // A stale runtime is dropped, and a fresh load replaces it.
        let idle = self
            .take(&configs)
            .and_then(|mut c| c.current().then_some(c));
        let cached = match idle {
            Some(c) => c,
            None => Cached::load(files)?,
        };
        Ok(Lent {
            cache: self,
            configs,
            cached: Some(cached),
        })
    }

    fn pools(&self) -> MutexGuard<'_, Vec<Pool>> {
        self.pools.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Take the most recently given back idle runtime of `configs` out of
    /// its pool.
    fn take(&self, configs: &[PathBuf]) -> Option<Cached> {
        let mut pools = self.pools();
        pools.iter_mut().find(|p| p.configs == configs)?.idle.pop()
    }

    /// Give `cached` back to the pool of `configs`, and make the pool when
    /// it doesn't exist yet. The pool then drops its least recently given
    /// back runtime if it has more than [`IDLE`].
    fn give_back(&self, configs: Vec<PathBuf>, cached: Cached) {
        let dropped = {
            let mut pools = self.pools();
            let at = match pools.iter().position(|p| p.configs == configs) {
                Some(i) => i,
                None => {
                    pools.push(Pool {
                        configs,
                        idle: Vec::new(),
                    });
                    pools.len() - 1
                }
            };
            let idle = &mut pools[at].idle;
            idle.push(cached);
            (idle.len() > IDLE).then(|| idle.remove(0))
        };
        // The dropped runtime is freed after the lock is released, so that
        // no call waits while it is freed.
        drop(dropped);
    }
}

/// A runtime lent to one call, which goes back to its pool when dropped.
pub struct Lent<'a> {
    cache: &'a ConfigCache,
    configs: Vec<PathBuf>,
    /// `Some` until the drop gives it back.
    cached: Option<Cached>,
}

impl Deref for Lent<'_> {
    type Target = Runtime;

    fn deref(&self) -> &Runtime {
        &self.cached.as_ref().expect("lent until dropped").runtime
    }
}

impl DerefMut for Lent<'_> {
    fn deref_mut(&mut self) -> &mut Runtime {
        &mut self.cached.as_mut().expect("lent until dropped").runtime
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        if let Some(cached) = self.cached.take() {
            let configs = std::mem::take(&mut self.configs);
            self.cache.give_back(configs, cached);
        }
    }
}

#[cfg(test)]
mod tests {
    use smllm_format::Origin;

    use super::*;

    fn machine(id: &str, description: &str) -> String {
        format!(
            "id: {id}\ndescription: {description}\ninitial: A\nmeta: {{ smllm: 1 }}\nstates:\n  A: {{ type: final }}\n"
        )
    }

    /// `id: description` of each loaded machine.
    fn loaded(rt: &Runtime) -> Vec<String> {
        let machines = &rt.engine.config().machines;
        machines
            .iter()
            .map(|m| format!("{}: {}", m.id, m.description.as_deref().unwrap_or("")))
            .collect()
    }

    /// The load of `lent`, identified by the time at which it started, a
    /// time shared by no other load of a test, because each load takes
    /// milliseconds.
    fn id(lent: &Lent<'_>) -> SystemTime {
        lent.cached.as_ref().unwrap().built
    }

    fn set_time(path: &std::path::Path, t: SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    // sokf-tests: MCP-1_AC-4
    #[test]
    fn a_changed_input_reloads_even_within_a_tick() {
        let d = crate::test_support::temp_dir("cache");
        let (config, m, x) = (
            d.join("config.toml"),
            d.join("m.smllm.yaml"),
            d.join("x.smllm.yaml"),
        );
        fs::write(&config, "[machines]\nfiles = [\"m.smllm.yaml\"]\n").unwrap();
        fs::write(&m, machine("m", "aaa")).unwrap();
        let files = [ConfigFile {
            path: config.clone(),
            origin: Origin::Explicit,
        }];
        let cache = ConfigCache::default();
        assert_eq!(loaded(&cache.lend(&files).unwrap()), ["m: aaa"]);
        // Same size, same timestamp (set back): only the bytes differ.
        let t = fs::metadata(&m).unwrap().modified().unwrap();
        fs::write(&m, machine("m", "bbb")).unwrap();
        set_time(&m, t);
        assert_eq!(loaded(&cache.lend(&files).unwrap()), ["m: bbb"]);
        // A missing machine file that appears is picked up.
        fs::write(
            &config,
            "[machines]\nfiles = [\"m.smllm.yaml\", \"x.smllm.yaml\"]\n",
        )
        .unwrap();
        assert_eq!(loaded(&cache.lend(&files).unwrap()), ["m: bbb"]);
        fs::write(&x, machine("x", "xxx")).unwrap();
        assert_eq!(loaded(&cache.lend(&files).unwrap()), ["m: bbb", "x: xxx"]);
        // The cache trusts old, unchanged files without reading them, and
        // reuses the load.
        let old = SystemTime::now() - Duration::from_secs(60);
        for f in [&config, &m, &x] {
            set_time(f, old);
        }
        let first = id(&cache.lend(&files).unwrap());
        let again = id(&cache.lend(&files).unwrap());
        assert_eq!(first, again);
        fs::remove_dir_all(d).ok();
    }

    /// The number of idle runtimes of `files`.
    fn idle(cache: &ConfigCache, files: &[ConfigFile]) -> usize {
        let configs: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
        let pools = cache.pools();
        pools
            .iter()
            .find(|p| p.configs == configs)
            .map_or(0, |p| p.idle.len())
    }

    // Calls in parallel each borrow a separate runtime, and when the
    // runtimes come back, the pool keeps at most `IDLE` of them.
    // sokf-tests: MCP-1_AC-7
    #[test]
    fn calls_in_parallel_borrow_separate_runtimes() {
        let d = crate::test_support::temp_dir("cache-pool");
        let config = d.join("config.toml");
        fs::write(&config, "[machines]\nfiles = [\"m.smllm.yaml\"]\n").unwrap();
        fs::write(d.join("m.smllm.yaml"), machine("m", "aaa")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(60);
        set_time(&config, old);
        set_time(&d.join("m.smllm.yaml"), old);
        let files = [ConfigFile {
            path: config,
            origin: Origin::Explicit,
        }];
        let cache = ConfigCache::default();
        let lent: Vec<Lent<'_>> = (0..IDLE + 2).map(|_| cache.lend(&files).unwrap()).collect();
        let last = id(&lent[IDLE + 1]);
        assert_eq!(idle(&cache, &files), 0);
        // The runtimes come back in order, so the pool drops the first two.
        drop(lent);
        assert_eq!(idle(&cache, &files), IDLE);
        // The next call takes the most recently given back runtime.
        assert_eq!(id(&cache.lend(&files).unwrap()), last);
        assert_eq!(idle(&cache, &files), IDLE);
        fs::remove_dir_all(d).ok();
    }

    // A save after the load read the file and before the cache reads it: the
    // cache can't tell which bytes the load saw, so the next call loads again.
    // sokf-tests: MCP-1_AC-4
    #[test]
    fn a_recent_file_is_never_trusted() {
        let d = crate::test_support::temp_dir("cache-race");
        let m = d.join("m.smllm.yaml");
        let built = SystemTime::now();
        fs::write(&m, machine("m", "bbb")).unwrap();
        set_time(&m, built);
        let mut seen = Seen::after(m.clone(), built);
        assert!(
            !seen.unchanged(built),
            "the load may have read the old bytes"
        );
        // The cache trusts a file older than the load.
        let old = built - Duration::from_secs(60);
        set_time(&m, old);
        let mut seen = Seen::after(m.clone(), built);
        assert!(seen.unchanged(built));
        fs::remove_dir_all(d).ok();
    }
}
