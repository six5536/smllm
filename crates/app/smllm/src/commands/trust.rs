//! `smllm trust [DIR] [--untrust] [--show]`: the folders in which the
//! commands of a state machine can run (CLI-16).

use serde_json::json;
use smllm_format::path_text;

use crate::{
    cli::TrustArgs,
    error::{Error, Result},
    output::{self, EXIT_OK},
    paths,
    store::FsStore,
    trust::canonical,
};

/// The path recorded by `smllm trust` for `dir`: its canonical path, or
/// for a folder that no longer exists, the canonical path of its parent
/// joined with its name, or else its absolute path.
fn recorded_path(dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    if let Ok(p) = canonical(dir) {
        return Ok(p);
    }
    if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name())
        && let Ok(p) = canonical(parent)
    {
        return Ok(p.join(name));
    }
    std::path::absolute(dir)
}

/// `smllm trust`: trust a folder, remove its trust, or list the trusted
/// folders.
pub fn trust(args: &TrustArgs) -> Result<u8> {
    let store = FsStore::user()?;
    let mut folders = store.trusted()?;
    // sokf-implements: CLI-16_AC-3
    if args.show {
        let shown: Vec<String> = folders.iter().map(|f| path_text(f)).collect();
        if args.json {
            output::json(&json!({ "folders": shown }))?;
        } else if shown.is_empty() {
            output::text("no trusted folders\n")?;
        } else {
            output::text(&format!("{}\n", shown.join("\n")))?;
        }
        return Ok(EXIT_OK);
    }
    let cwd = paths::cwd()?;
    let dir = args
        .dir
        .as_ref()
        .map_or_else(|| cwd.clone(), |d| cwd.join(d));
    let (folder, changed) = if args.untrust {
        // sokf-implements: CLI-16_AC-2
        // For a folder that no longer exists, `recorded_path` builds the
        // recorded path from the canonical path of the folder's parent.
        let folder = recorded_path(&dir).map_err(|e| Error::io(&dir, e))?;
        let before = folders.len();
        folders.retain(|f| *f != folder);
        let changed = folders.len() != before;
        // A folder below a recorded one stays trusted through it.
        if !changed && let Some(above) = folders.iter().find(|f| folder.starts_with(f)) {
            let line = format!(
                "{} was not trusted itself, and stays trusted through {}",
                path_text(&folder),
                path_text(above)
            );
            if args.json {
                output::json(&json!({
                    "folder": path_text(&folder),
                    "trusted": true,
                    "changed": false,
                    "through": path_text(above),
                }))?;
            } else {
                output::text(&format!("{line}\n"))?;
            }
            return Ok(EXIT_OK);
        }
        (folder, changed)
    } else {
        // sokf-implements: CLI-16_AC-1
        let folder = match canonical(&dir) {
            Ok(p) if p.is_dir() => p,
            Ok(_) => return Err(Error::msg(format!("{} is not a folder", path_text(&dir)))),
            Err(_) => {
                return Err(Error::msg(format!(
                    "{} is not a folder that exists",
                    path_text(&dir)
                )));
            }
        };
        // A folder below a recorded one is trusted through it already.
        if let Some(above) = folders
            .iter()
            .find(|f| folder.starts_with(f) && **f != folder)
        {
            let line = format!(
                "{} is already trusted through {}",
                path_text(&folder),
                path_text(above)
            );
            if args.json {
                output::json(&json!({
                    "folder": path_text(&folder),
                    "trusted": true,
                    "changed": false,
                    "through": path_text(above),
                }))?;
            } else {
                output::text(&format!("{line}\n"))?;
            }
            return Ok(EXIT_OK);
        }
        let changed = !folders.contains(&folder);
        if changed {
            folders.push(folder.clone());
        }
        (folder, changed)
    };
    if changed {
        store.put_trusted(&folders)?;
    }
    let shown = path_text(&folder);
    if args.json {
        output::json(&json!({
            "folder": shown,
            "trusted": !args.untrust,
            "changed": changed,
        }))?;
    } else {
        let line = match (args.untrust, changed) {
            (false, true) => format!("trusted {shown}"),
            (false, false) => format!("{shown} is already trusted"),
            (true, true) => format!("untrusted {shown}"),
            (true, false) => format!("{shown} was not trusted"),
        };
        output::text(&format!("{line}\n"))?;
    }
    Ok(EXIT_OK)
}
