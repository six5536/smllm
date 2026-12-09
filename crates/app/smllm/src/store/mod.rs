//! The file store: sessions, bindings, the audit ([`audit`]), and the
//! trusted folders ([`trust`]) under the user's state directory, and
//! instances and history in `state/` beside their config ([`instances`]).
//! The store uses atomic writes, a file lock, and instance versions (STO,
//! AGT-10).

mod audit;
mod instances;
#[cfg(test)]
mod races;
mod trust;

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::fs as fs_kit;
use smllm_core::{
    host::{HostError, Store},
    record::{AuditEntry, HistoryEntry, Instance, Session, Status},
};

// sokf-implements: STORE-1_AC-1
/// Sessions under `user`, and instances under each machine's state
/// directory.
pub struct FsStore {
    user: PathBuf,
    machines: HashMap<String, PathBuf>,
}

fn other(e: impl std::fmt::Display) -> HostError {
    HostError::Other(e.to_string())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, HostError> {
    read_json_why(path).map_err(|why| other(format!("{}: {why}", smllm_format::path_text(path))))
}

/// The JSON of the file at `path`, `None` when there is no file, or the
/// reason why the file can't be read. The reason leaves out the path, for a
/// finding that gives the file separately.
fn read_json_why<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(smllm_format::io_reason(&e)),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("it isn't valid JSON: {e}"))
}

/// Write through a temporary file and a rename, so that readers never see
/// half a file.
// sokf-implements: STORE-4_AC-1
fn write(path: &Path, text: &str) -> Result<(), HostError> {
    fs_kit::write_atomic(path, text).map_err(other)
}

/// A file name from any text, such as a harness session id.
fn safe(name: &str) -> String {
    // Distinct texts give distinct names: `_` and the other bytes are
    // %-escaped, so `a/b` and `a_b` differ.
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl FsStore {
    /// A store with sessions under `user`. `machines` maps each machine id
    /// to its state directory.
    pub fn new(user: PathBuf, machines: HashMap<String, PathBuf>) -> Self {
        Self { user, machines }
    }

    /// A store of sessions and bindings only, with no machine configured.
    pub fn user() -> crate::error::Result<Self> {
        Ok(Self::new(crate::paths::user_state_dir()?, HashMap::new()))
    }

    fn session_path(&self, key: &str) -> PathBuf {
        self.user
            .join("sessions")
            .join(format!("{}.json", safe(key)))
    }

    fn machine_dir(&self, machine: &str) -> Result<PathBuf, HostError> {
        self.machines
            .get(machine)
            .map(|d| d.join(safe(machine)))
            .ok_or_else(|| other(format!("state machine {machine} is not configured")))
    }

    /// Every session, newest first.
    pub fn sessions(&self) -> Result<Vec<Session>, HostError> {
        let dir = self.user.join("sessions");
        let mut out: Vec<Session> = Vec::new();
        let Ok(rd) = fs::read_dir(&dir) else {
            return Ok(out);
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json")
                && let Some(s) = read_json(&p)?
            {
                out.push(s);
            }
        }
        out.sort_by(|a, b| b.last_active.cmp(&a.last_active).then(a.key.cmp(&b.key)));
        Ok(out)
    }

    /// The history of an instance.
    pub fn history(&self, machine: &str, id: &str) -> Result<Vec<HistoryEntry>, HostError> {
        let dir = self.machine_dir(machine)?;
        let Some(text) = fs_kit::read_text(&instances::history_path(&dir, id)).map_err(other)?
        else {
            return Ok(Vec::new());
        };
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).map_err(other))
            .collect()
    }

    /// The lines of session `key`'s audit, as the file contains them, or
    /// none when the session has no audit file.
    pub fn audit(&self, key: &str) -> Result<Option<Vec<String>>, HostError> {
        audit::read(&audit::path(&self.user, key))
    }

    /// Every instance file of `machine` on every shelf: the readable
    /// instances by id, and the unreadable files with the reason for each,
    /// which `validate` reports (STORE-1).
    pub fn scan(&self, machine: &str) -> (Vec<Instance>, Vec<(PathBuf, String)>) {
        match self.machine_dir(machine) {
            Ok(dir) => instances::scan(&dir, None),
            Err(_) => (Vec::new(), Vec::new()),
        }
    }

    /// The ref marker files of `machine` that can't be read, with the reason
    /// for each, which `validate` reports. smllm finds refs without them.
    pub fn unreadable_markers(&self, machine: &str) -> Vec<(PathBuf, String)> {
        self.machine_dir(machine)
            .map(|dir| instances::unreadable_markers(&dir))
            .unwrap_or_default()
    }

    /// Keep instance state out of git (O6: private in v1).
    // sokf-implements: STORE-1_AC-2
    fn ignore_state(&self, machine_dir: &Path) {
        if let Some(state) = machine_dir.parent() {
            let gi = state.join(".gitignore");
            if !gi.exists() {
                let _ = fs::create_dir_all(state);
                let _ = fs::write(gi, "# smllm instance state: private to this checkout.\n*\n");
            }
        }
    }
}

impl Store for FsStore {
    fn session(&mut self, key: &str) -> Result<Option<Session>, HostError> {
        read_json(&self.session_path(key))
    }

    fn put_session(&mut self, session: &Session) -> Result<(), HostError> {
        let text = serde_json::to_string_pretty(session).map_err(other)?;
        write(&self.session_path(&session.key), &text)
    }

    fn binding(&mut self, harness: &str, host_session: &str) -> Result<Option<String>, HostError> {
        let p = self
            .user
            .join("bindings")
            .join(safe(harness))
            .join(safe(host_session));
        Ok(fs_kit::read_text(&p)
            .map_err(other)?
            .map(|k| k.trim().to_string()))
    }

    fn put_binding(
        &mut self,
        harness: &str,
        host_session: &str,
        key: &str,
    ) -> Result<(), HostError> {
        let p = self
            .user
            .join("bindings")
            .join(safe(harness))
            .join(safe(host_session));
        write(&p, key)
    }

    fn instance(&mut self, machine: &str, id: &str) -> Result<Option<Instance>, HostError> {
        let Ok(dir) = self.machine_dir(machine) else {
            return Ok(None);
        };
        Ok(instances::find(&dir, id)?.map(|(_, i)| i))
    }

    /// The machine's readable instances. An unreadable or corrupt file is
    /// skipped, so that one bad file can't break every idle list and status
    /// line, and `validate` reports it ([`FsStore::scan`]).
    fn instances(&mut self, machine: &str) -> Result<Vec<Instance>, HostError> {
        Ok(self.scan(machine).0)
    }

    /// Only one shelf, so that a paused list reads no completed instance.
    fn instances_with(
        &mut self,
        machine: &str,
        status: Status,
    ) -> Result<Vec<Instance>, HostError> {
        Ok(match self.machine_dir(machine) {
            Ok(dir) => instances::scan(&dir, Some(status)).0,
            Err(_) => Vec::new(),
        })
    }

    /// A listing of one shelf, which reads no file.
    fn count(&mut self, machine: &str, status: Status) -> Result<usize, HostError> {
        Ok(match self.machine_dir(machine) {
            Ok(dir) => instances::count(&dir, status),
            Err(_) => 0,
        })
    }

    /// The newest files of one shelf only.
    fn recent(
        &mut self,
        machine: &str,
        status: Status,
        limit: usize,
    ) -> Result<Vec<Instance>, HostError> {
        Ok(match self.machine_dir(machine) {
            Ok(dir) => instances::recent(&dir, status, limit),
            Err(_) => Vec::new(),
        })
    }

    /// One read of a marker file.
    fn instance_by_ref(
        &mut self,
        machine: &str,
        r#ref: &str,
    ) -> Result<Option<Instance>, HostError> {
        let Ok(dir) = self.machine_dir(machine) else {
            return Ok(None);
        };
        instances::by_ref(&dir, r#ref)
    }

    fn put_instance(&mut self, instance: &Instance) -> Result<(), HostError> {
        let dir = self.machine_dir(&instance.machine)?;
        self.ignore_state(&dir);
        instances::put(&dir, instance)
    }

    fn append_history(
        &mut self,
        machine: &str,
        id: &str,
        entry: &HistoryEntry,
    ) -> Result<(), HostError> {
        let dir = self.machine_dir(machine)?;
        let path = instances::history_path(&dir, id);
        fs::create_dir_all(path.parent().unwrap_or(&dir)).map_err(other)?;
        let mut line = serde_json::to_string(entry).map_err(other)?;
        line.push('\n');
        let mut f: File = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(other)?;
        f.write_all(line.as_bytes()).map_err(other)
    }

    // sokf-implements: STORE-5_AC-1
    fn wants_audit(&self) -> bool {
        true
    }

    fn append_audit(&mut self, entry: &AuditEntry, reply: &str) -> Result<(), HostError> {
        let line = audit::line(entry, reply)?;
        audit::append(&audit::path(&self.user, &entry.session), &line)
    }
}

#[cfg(test)]
mod tests {
    use smllm_core::{SmallMap, record::Status};

    use super::*;

    pub(super) fn inst(v: u64) -> Instance {
        Instance {
            id: "i-1".into(),
            machine: "dev".into(),
            r#ref: None,
            state: "A".into(),
            status: Status::Active,
            holder: None,
            version: v,
            visits: SmallMap::new(),
            resume_state: None,
            cwd: None,
            created: 0,
            updated: 0,
        }
    }

    // sokf-tests: STORE-3_AC-1
    // sokf-tests: AGT-10_AC-4
    // sokf-tests: STORE-4_AC-1
    #[test]
    fn versions_guard_instance_writes_and_history_appends() {
        let d = crate::test_support::temp_dir("store");
        let mut s = FsStore::new(
            d.join("user"),
            [("dev".to_string(), d.join("proj/state"))].into(),
        );
        assert_eq!(s.put_instance(&inst(2)), Err(HostError::Conflict));
        s.put_instance(&inst(1)).unwrap();
        assert_eq!(s.put_instance(&inst(1)), Err(HostError::Conflict));
        s.put_instance(&inst(2)).unwrap();
        assert_eq!(s.instance("dev", "i-1").unwrap().unwrap().version, 2);
        assert_eq!(s.instances("dev").unwrap().len(), 1);
        assert!(d.join("proj/state/.gitignore").is_file());
        // A second new instance with a ref already taken is a conflict.
        let mut a = inst(3);
        a.r#ref = Some("GH-1".into());
        s.put_instance(&a).unwrap();
        let mut b = inst(1);
        b.id = "i-2".into();
        b.r#ref = Some("GH-1".into());
        assert_eq!(s.put_instance(&b), Err(HostError::Conflict));
        b.r#ref = Some("i-1".into());
        assert_eq!(s.put_instance(&b), Err(HostError::Conflict));
        b.r#ref = Some("GH-2".into());
        s.put_instance(&b).unwrap();
        // Only a new ref is checked against the others, so a clash made by
        // hand doesn't stop the instance from saving.
        let mut clash = b.clone();
        clash.id = "i-3".into();
        fs::write(
            d.join("proj/state/dev/active/i-3.json"),
            serde_json::to_string(&clash).unwrap(),
        )
        .unwrap();
        b.version += 1;
        s.put_instance(&b).unwrap();
        fs::remove_file(d.join("proj/state/dev/active/i-3.json")).unwrap();
        // A corrupt instance file is skipped and reported.
        fs::write(d.join("proj/state/dev/active/i-bad.json"), "{ nope").unwrap();
        assert_eq!(s.instances("dev").unwrap().len(), 2);
        let bad = s.scan("dev").1;
        assert_eq!(bad.len(), 1);
        assert!(bad[0].0.ends_with("i-bad.json"), "{bad:?}");
        s.append_history(
            "dev",
            "i-1",
            &HistoryEntry {
                event: "a".into(),
                ..Default::default()
            },
        )
        .unwrap();
        s.append_history(
            "dev",
            "i-1",
            &HistoryEntry {
                event: "b".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.history("dev", "i-1").unwrap().len(), 2);
        assert!(s.instance("nope", "x").unwrap().is_none());
        assert!(s.instances("nope").unwrap().is_empty());
        s.put_binding("claude", "a/b", "sm-1").unwrap();
        assert_eq!(s.binding("claude", "a/b").unwrap().as_deref(), Some("sm-1"));
        assert!(s.binding("claude", "zz").unwrap().is_none());
        assert!(
            s.binding("claude", "a_b").unwrap().is_none(),
            "a/b and a_b are distinct"
        );
        assert_eq!(safe("sm-1"), "sm-1");
        let sess = Session {
            key: "sm-1".into(),
            ..Default::default()
        };
        s.put_session(&sess).unwrap();
        assert_eq!(s.session("sm-1").unwrap(), Some(sess));
        assert_eq!(s.sessions().unwrap().len(), 1);
        fs::remove_dir_all(d).ok();
    }

    // `count` lists a shelf. `recent` reads only the shelf's newest files,
    // including the files whose times tie, and orders them as the idle list
    // does (AGT-9).
    // sokf-tests: AGT-9_AC-2
    #[test]
    fn count_and_recent_read_little() {
        let d = crate::test_support::temp_dir("recent");
        let paused = d.join("state/dev/paused");
        let mut s = FsStore::new(
            d.join("user"),
            [("dev".to_string(), d.join("state"))].into(),
        );
        assert_eq!(s.count("dev", Status::Paused).unwrap(), 0);
        assert!(s.recent("dev", Status::Paused, 3).unwrap().is_empty());
        for n in 0..6u64 {
            let mut i = inst(1);
            i.id = format!("i-{n}");
            i.status = Status::Paused;
            // Two instances share the newest time, and the label orders them.
            i.updated = if n >= 4 { 100 } else { n };
            s.put_instance(&i).unwrap();
        }
        let mut a = inst(1);
        a.id = "i-a".into();
        s.put_instance(&a).unwrap();
        assert_eq!(s.count("dev", Status::Paused).unwrap(), 6);
        assert_eq!(s.count("dev", Status::Active).unwrap(), 1);
        let ids = |v: Vec<Instance>| v.into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(
            ids(s.recent("dev", Status::Paused, 3).unwrap()),
            ["i-4", "i-5", "i-3"]
        );
        // `recent` doesn't count a file that can't be read as an instance.
        fs::write(paused.join("i-z.json"), "{ nope").unwrap();
        assert_eq!(
            ids(s.recent("dev", Status::Paused, 2).unwrap()),
            ["i-4", "i-5"]
        );
        // When every file has the same time, as with a coarse clock,
        // `recent` reads every file, and `updated` still orders them.
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for e in fs::read_dir(&paused).unwrap().flatten() {
            fs::File::options()
                .write(true)
                .open(e.path())
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        assert_eq!(
            ids(s.recent("dev", Status::Paused, 2).unwrap()),
            ["i-4", "i-5"]
        );
        fs::remove_dir_all(d).ok();
    }

    // A shelf for each status (`active/`, …, `done/`), refs as marker files,
    // and histories in `history/`. Reads write nothing.
    // sokf-tests: AGT-10_AC-4
    // sokf-tests: AGT-10_AC-5
    #[test]
    fn shelves_and_markers() {
        let d = crate::test_support::temp_dir("shelves");
        let dev = d.join("state/dev");
        let mut s = FsStore::new(
            d.join("user"),
            [("dev".to_string(), d.join("state"))].into(),
        );
        // A machine with no state yet reads as empty, and a read writes
        // nothing.
        assert!(s.instances_with("dev", Status::Paused).unwrap().is_empty());
        assert!(s.instance_by_ref("dev", "R1").unwrap().is_none());
        assert!(s.history("dev", "i-a").unwrap().is_empty());
        assert!(!d.join("state").exists());
        let mut a = inst(1);
        a.id = "i-a".into();
        a.r#ref = Some("R1".into());
        let mut b = inst(1);
        b.id = "i-b".into();
        b.r#ref = Some("R2".into());
        b.status = Status::Completed;
        s.put_instance(&a).unwrap();
        s.put_instance(&b).unwrap();
        s.append_history("dev", "i-a", &HistoryEntry::default())
            .unwrap();
        assert!(dev.join("active/i-a.json").is_file() && dev.join("done/i-b.json").is_file());
        assert!(dev.join("history/i-a.jsonl").is_file());
        assert_eq!(s.history("dev", "i-a").unwrap().len(), 1);
        assert_eq!(s.instance_by_ref("dev", "R2").unwrap().unwrap().id, "i-b");
        fs::write(dev.join("active/i-c.json"), "{ nope").unwrap();
        assert_eq!(s.instances("dev").unwrap().len(), 2);
        assert_eq!(s.scan("dev").1.len(), 1);
        fs::remove_file(dev.join("active/i-c.json")).unwrap();

        // Completing an instance moves its file, and a paused list never
        // reads `done/`.
        a.version = 2;
        a.status = Status::Completed;
        s.put_instance(&a).unwrap();
        assert!(dev.join("done/i-a.json").is_file() && !dev.join("active/i-a.json").exists());
        let mut misplaced = inst(1);
        misplaced.id = "i-x".into();
        misplaced.status = Status::Paused;
        fs::write(
            dev.join("done/i-x.json"),
            serde_json::to_string(&misplaced).unwrap(),
        )
        .unwrap();
        assert!(s.instances_with("dev", Status::Paused).unwrap().is_empty());
        fs::remove_file(dev.join("done/i-x.json")).unwrap();

        // A ref's marker. A marker left by a failed write doesn't reserve the
        // ref.
        assert_eq!(
            fs::read_to_string(dev.join("refs/r1.json")).unwrap(),
            r#"{"R1":"i-a"}"#
        );
        fs::write(dev.join("refs/r9.json"), r#"{"R9":"i-a"}"#).unwrap();
        let mut c = inst(1);
        c.id = "i-d".into();
        c.r#ref = Some("R9".into());
        s.put_instance(&c).unwrap();
        assert_eq!(s.instance_by_ref("dev", "R9").unwrap().unwrap().id, "i-d");
        c.id = "i-e".into();
        assert_eq!(s.put_instance(&c), Err(HostError::Conflict));
        assert!(s.instance_by_ref("dev", "nope").unwrap().is_none());

        // A corrupt marker costs a scan, never an error. `validate` reports
        // the corrupt marker, and a write rebuilds it.
        fs::write(dev.join("refs/r9.json"), "{ nope").unwrap();
        assert_eq!(s.unreadable_markers("dev").len(), 1);
        assert_eq!(s.instance_by_ref("dev", "R9").unwrap().unwrap().id, "i-d");
        let mut r10 = inst(1);
        r10.id = "i-r".into();
        r10.r#ref = Some("r9".into());
        s.put_instance(&r10).unwrap();
        assert!(s.unreadable_markers("dev").is_empty());
        assert_eq!(s.instance_by_ref("dev", "R9").unwrap().unwrap().id, "i-d");
        assert_eq!(s.instance_by_ref("dev", "r9").unwrap().unwrap().id, "i-r");

        // Refs that differ only in case share a marker, but not an instance.
        // A long ref gets a short marker name.
        let long = "x/".repeat(150);
        for (id, r) in [
            ("i-f", "gh-1"),
            ("i-g", "GH-1"),
            ("i-h", long.as_str()),
            ("i-i", ""),
        ] {
            let mut i = inst(1);
            i.id = id.into();
            i.r#ref = Some(r.into());
            s.put_instance(&i).unwrap();
        }
        assert_eq!(s.instance_by_ref("dev", "gh-1").unwrap().unwrap().id, "i-f");
        assert_eq!(s.instance_by_ref("dev", "GH-1").unwrap().unwrap().id, "i-g");
        assert_eq!(s.instance_by_ref("dev", &long).unwrap().unwrap().id, "i-h");
        assert_eq!(s.instance_by_ref("dev", "").unwrap().unwrap().id, "i-i");
        let mut dup = inst(1);
        dup.id = "i-j".into();
        dup.r#ref = Some("GH-1".into());
        assert_eq!(s.put_instance(&dup), Err(HostError::Conflict));
        assert!(
            fs::read_dir(dev.join("refs"))
                .unwrap()
                .flatten()
                .all(|e| e.file_name().len() <= 125)
        );
        fs::remove_dir_all(d).ok();
    }
}
