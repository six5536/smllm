//! Instances on disk: a shelf for each status, `<machine>/active/`,
//! `interrupted/`, `paused/`, and `done/` (completed), each ref in a marker
//! file under `<machine>/refs/`, and each history in
//! `<machine>/history/<id>.jsonl`. The layout is the index: a count is a
//! listing, the idle list reads only the newest paused files, and a ref is
//! one file, however much history `done/` keeps (AGT-10). Reads never
//! write, and a write creates the folders that it needs.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use smllm_core::{
    host::HostError,
    record::{Instance, Status},
};

use super::{other, read_json, read_json_why, safe, write};

const ACTIVE: &str = "active";
const INTERRUPTED: &str = "interrupted";
const PAUSED: &str = "paused";
const DONE: &str = "done";
/// Every shelf: the live ones, then `done/`.
const SHELVES: [&str; 4] = [ACTIVE, INTERRUPTED, PAUSED, DONE];
const REFS: &str = "refs";
const HISTORY: &str = "history";

/// Instance `id`'s history: `<machine>/history/<id>.jsonl`.
pub(super) fn history_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(HISTORY).join(format!("{}.jsonl", safe(id)))
}

/// The directory that contains each instance with `status`.
fn shelf(status: Status) -> &'static str {
    match status {
        Status::Active => ACTIVE,
        Status::Interrupted => INTERRUPTED,
        Status::Paused => PAUSED,
        Status::Completed => DONE,
    }
}

fn file_name(id: &str) -> String {
    format!("{}.json", safe(id))
}

/// Held with every machine's file lock, because on some file systems, such
/// as NFS on Linux, a file lock belongs to the process and doesn't exclude
/// the MCP server's other threads, which run the calls of other sessions.
static IN_PROCESS: Mutex<()> = Mutex::new(());

/// Run `f` while this process has the machine's lock (`<machine>/.lock`),
/// and no other thread of the process has any machine's lock.
fn locked<T>(dir: &Path, f: impl FnOnce() -> Result<T, HostError>) -> Result<T, HostError> {
    let _thread = IN_PROCESS.lock().unwrap_or_else(PoisonError::into_inner);
    fs::create_dir_all(dir).map_err(other)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".lock"))
        .map_err(other)?;
    lock.lock().map_err(other)?;
    let result = f();
    let _ = lock.unlock();
    result
}

/// Instance `id` and the path of its file. The search tries every shelf in
/// turn, then the live shelves again, because a status change moves a file
/// without the reader's lock, as a reopen from `done/` back to a live shelf
/// or a pause from `active/` to `paused/` does. On a case-insensitive file
/// system `I-X.json` opens `i-x.json`, so only the exact id counts.
pub(super) fn find(dir: &Path, id: &str) -> Result<Option<(PathBuf, Instance)>, HostError> {
    let name = file_name(id);
    // A name too long for a file name is no stored id, because smllm
    // generates short ids, but a ref looked up as an id can be that long.
    if name.len() > 255 {
        return Ok(None);
    }
    for s in SHELVES.iter().chain(&SHELVES[..3]) {
        let p = dir.join(s).join(&name);
        if let Some(i) = read_json::<Instance>(&p)?.filter(|i| i.id == id) {
            return Ok(Some((p, i)));
        }
    }
    Ok(None)
}

/// The longest name of a ref marker, before `.json`. A longer name is cut
/// and ends in a hash.
const MAX_MARKER: usize = 120;

/// The marker file of `r#ref`: a bucket of `ref → id` entries, named by
/// the ref folded to lower case, so that refs that differ only in case
/// share a bucket on every system, rather than share one file without
/// notice on macOS and Windows. A name over [`MAX_MARKER`] bytes is cut and
/// ends in the ref's FNV-1a hash. The name of the empty ref's marker is
/// `~`.
fn marker(dir: &Path, r#ref: &str) -> PathBuf {
    let mut name = safe(r#ref).to_ascii_lowercase();
    if name.is_empty() {
        // The empty ref, which no pattern forbids. `safe` never gives `~`.
        name.push('~');
    } else if name.len() > MAX_MARKER {
        let hash = r#ref.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
        });
        name.truncate(MAX_MARKER - 17);
        name.push_str(&format!("~{hash:016x}"));
    }
    dir.join(REFS).join(format!("{name}.json"))
}

type Bucket = BTreeMap<String, String>;

/// Record that instance `id` has `r#ref`. An unreadable marker is rebuilt
/// from the instances first.
fn add_ref(dir: &Path, r#ref: &str, id: &str) -> Result<(), HostError> {
    let path = marker(dir, r#ref);
    let mut bucket: Bucket = match read_json(&path) {
        Ok(b) => b.unwrap_or_default(),
        Err(_) => scan(dir, None)
            .0
            .into_iter()
            .filter_map(|i| Some((i.r#ref?, i.id)))
            .filter(|(r, _)| marker(dir, r) == path)
            .collect(),
    };
    bucket.insert(r#ref.to_string(), id.to_string());
    write(&path, &serde_json::to_string(&bucket).map_err(other)?)
}

/// The instance whose ref is `r#ref`: the instance that the ref's marker
/// lists, if that instance has the ref. A marker left by a failed write can
/// list an instance that doesn't. The markers are derived from the
/// instances, which contain their refs, so an unreadable marker costs a
/// scan, never an error.
pub(super) fn by_ref(dir: &Path, r#ref: &str) -> Result<Option<Instance>, HostError> {
    let bucket: Option<Bucket> = match read_json(&marker(dir, r#ref)) {
        Ok(b) => b,
        Err(_) => {
            return Ok(scan(dir, None)
                .0
                .into_iter()
                .find(|i| i.r#ref.as_deref() == Some(r#ref)));
        }
    };
    let Some(id) = bucket.as_ref().and_then(|b| b.get(r#ref)) else {
        return Ok(None);
    };
    Ok(find(dir, id)?
        .map(|(_, i)| i)
        .filter(|i| i.r#ref.as_deref() == Some(r#ref)))
}

/// The marker files that can't be read, with the reason for each, which
/// `validate` reports.
pub(super) fn unreadable_markers(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(rd) = fs::read_dir(dir.join(REFS)) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, String)> = rd
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| read_json_why::<Bucket>(&p).err().map(|why| (p, why)))
        .collect();
    out.sort();
    out
}

/// Add the readable instances of one shelf, and its unreadable files with
/// the reason for each, to `out`.
fn scan_shelf(dir: &Path, out: &mut (Vec<Instance>, Vec<(PathBuf, String)>)) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x == "json") {
            continue;
        }
        match read_json_why::<Instance>(&p) {
            Ok(Some(i)) => out.0.push(i),
            Ok(None) => {}
            Err(why) => out.1.push((p, why)),
        }
    }
}

/// Every instance file of every shelf (`None`), or of the shelf for
/// `status`, sorted by id.
pub(super) fn scan(dir: &Path, status: Option<Status>) -> (Vec<Instance>, Vec<(PathBuf, String)>) {
    let mut out = (Vec::new(), Vec::new());
    match status {
        Some(s) => {
            scan_shelf(&dir.join(shelf(s)), &mut out);
            out.0.retain(|i| i.status == s);
        }
        None => {
            for s in SHELVES {
                scan_shelf(&dir.join(s), &mut out);
            }
        }
    }
    out.0.sort_by(|a, b| a.id.cmp(&b.id));
    // An instance that moves between shelves while they are read can appear
    // on two of them.
    out.0.dedup_by(|a, b| a.id == b.id);
    out.1.sort();
    out
}

/// The instance files of one shelf, newest first by modification time.
fn listing(dir: &Path) -> Vec<(std::time::SystemTime, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
}

/// How many instances have `status`: a listing of its shelf, no file read.
pub(super) fn count(dir: &Path, status: Status) -> usize {
    let Ok(rd) = fs::read_dir(dir.join(shelf(status))) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .count()
}

/// The `limit` most recently updated instances with `status`, newest first,
/// with ties ordered by label. A file is written whenever its instance is,
/// so its time follows `updated`. Only the newest files are read, and any
/// file whose time ties with that of the last one kept, as happens with a
/// coarse clock. The instances read are then ordered by `updated`.
pub(super) fn recent(dir: &Path, status: Status, limit: usize) -> Vec<Instance> {
    let files = listing(&dir.join(shelf(status)));
    let mut read = Vec::new();
    let mut last = None;
    for (time, path) in files {
        if read.len() >= limit && last.is_some_and(|t| time < t) {
            break;
        }
        if let Ok(Some(i)) = read_json::<Instance>(&path)
            && i.status == status
        {
            last = Some(time);
            read.push(i);
        }
    }
    smllm_core::host::newest_first(&mut read);
    read.truncate(limit);
    read
}

/// Save `instance` (AGT-10). The version must follow the stored one. A new
/// ref must be free, which means that no other instance has it as its ref
/// or its id, and the ref gets its marker. The file is written where it is,
/// then renamed to its shelf, so that it is never missing and never on both
/// shelves.
// sokf-implements: STORE-3_AC-1
// sokf-implements: AGT-10_AC-4
pub(super) fn put(dir: &Path, instance: &Instance) -> Result<(), HostError> {
    locked(dir, || {
        let stored = find(dir, &instance.id)?;
        let version = stored.as_ref().map_or(0, |(_, i)| i.version);
        // sokf-implements: STORE-3_AC-2
        if instance.version != version + 1 {
            return Err(HostError::Conflict);
        }
        let stored_ref = stored.as_ref().and_then(|(_, i)| i.r#ref.as_deref());
        if let Some(r) = instance.r#ref.as_deref()
            && stored_ref != Some(r)
        {
            let another = |i: Option<Instance>| i.is_some_and(|i| i.id != instance.id);
            if another(by_ref(dir, r)?) || another(find(dir, r)?.map(|(_, i)| i)) {
                return Err(HostError::Conflict);
            }
            add_ref(dir, r, &instance.id)?;
        }
        let text = serde_json::to_string_pretty(instance).map_err(other)?;
        let target = dir
            .join(shelf(instance.status))
            .join(file_name(&instance.id));
        match stored {
            Some((from, _)) if from != target => {
                write(&from, &text)?;
                fs::create_dir_all(dir.join(shelf(instance.status))).map_err(other)?;
                fs::rename(&from, &target).map_err(other)
            }
            _ => write(&target, &text),
        }
    })
}
