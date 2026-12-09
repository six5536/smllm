//! The trusted folders of a session, in which the CLI admits an instance's
//! working directory and runs its commands (CLI-16).

use std::path::{Path, PathBuf};

use smllm_core::{host::Directories, record::Session};

/// The trusted folders of one session, as canonical paths (`CLI-16`): the
/// folders recorded by `smllm trust`, the project folder of each of the
/// session's configs, the folder of each machine file loaded from those
/// configs, and the session's working folder. A folder below one of them is
/// trusted too.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    roots: Vec<PathBuf>,
    /// Why the store couldn't read the recorded folders. Each refusal gives
    /// this reason. When the file is damaged, only the folders recorded in it
    /// lose their trust, and the session's other folders stay trusted.
    unread: Option<String>,
}

impl Trust {
    /// The trust of a session with the working folder `cwd`, the config
    /// files `configs`, and the machine files `machines` loaded from them.
    /// `recorded` gives the folders recorded by `smllm trust`, or the reason
    /// why the store couldn't read them. A config in a `.smllm` folder gives
    /// the folder above it, its project. Any other config, such as the user
    /// config, gives no folder. Each machine file gives its folder. A folder
    /// that no longer exists is left out.
    // sokf-implements: CLI-16_AC-4
    // sokf-implements: CLI-16_AC-6
    pub fn new(
        cwd: &str,
        configs: &[String],
        machines: &[PathBuf],
        recorded: Result<Vec<PathBuf>, String>,
    ) -> Self {
        let mut roots = Vec::new();
        let mut add = |p: &Path| {
            if let Ok(c) = canonical(p)
                && !roots.contains(&c)
            {
                roots.push(c);
            }
        };
        let (recorded, unread) = match recorded {
            Ok(r) => (r, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        for r in &recorded {
            add(r);
        }
        for c in configs {
            if let Some(dir) = Path::new(c).parent()
                && dir
                    .file_name()
                    .is_some_and(|n| n == crate::paths::PROJECT_DIR)
                && let Some(project) = dir.parent()
            {
                add(project);
            }
        }
        for m in machines {
            if let Some(dir) = m.parent() {
                add(dir);
            }
        }
        if !cwd.is_empty() {
            add(Path::new(cwd));
        }
        Self { roots, unread }
    }

    /// The canonical path of `dir` when it is a folder that exists and is
    /// trusted, or the reason why not, which gives the folder and, for a
    /// folder that isn't trusted, the command that trusts it.
    // sokf-implements: CLI-16_AC-5
    pub fn check(&self, dir: &Path) -> Result<PathBuf, String> {
        let full = match canonical(dir) {
            Ok(p) if p.is_dir() => p,
            Ok(_) => return Err(format!("{} is not a folder", smllm_format::path_text(dir))),
            Err(_) => {
                return Err(format!(
                    "{} is not a folder that exists",
                    smllm_format::path_text(dir)
                ));
            }
        };
        if self.roots.iter().any(|r| full.starts_with(r)) {
            return Ok(full);
        }
        let shown = smllm_format::path_text(&full);
        let arg = shell_arg(&shown);
        let mut reason = format!(
            "{shown} is not a trusted folder; the user can trust it with smllm trust {arg}"
        );
        if let Some(e) = &self.unread {
            reason.push_str(&format!(", after fixing the trusted folders: {e}"));
        }
        Err(reason)
    }
}

impl Directories for Trust {
    /// The runtime builds the trust of the call's session, so `session` adds
    /// nothing to it.
    fn admit(&self, _session: &Session, base: &str, dir: &str) -> Result<String, String> {
        self.check(&Path::new(base).join(dir))
            .map(|p| smllm_format::path_text(&p))
    }
}

/// `text` as one argument of a command pasted into a shell: as it is when
/// it contains only letters, digits, and `/._-:~`, and otherwise in single
/// quotes, or in double quotes for Windows' `cmd`.
fn shell_arg(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-:~".contains(c);
    if text.chars().all(plain) {
        text.to_string()
    } else if cfg!(windows) {
        format!("\"{text}\"")
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// `path` with every symbolic link and `..` resolved, and on Windows in its
/// ordinary form, without the `\\?\` prefix that `canonicalize` adds, so
/// that the agent reads `C:/work`, and the path that smllm shows gives the
/// same path when it is read back.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let full = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    {
        let text = full.to_string_lossy().into_owned();
        if let Some(ordinary) = ordinary(&text) {
            return Ok(PathBuf::from(ordinary));
        }
    }
    Ok(full)
}

/// A verbatim Windows path in its ordinary form: `\\?\C:\x` as `C:\x`, and
/// `\\?\UNC\server\share\x` as `\\server\share\x`, or `None` for any other
/// path.
#[cfg(any(windows, test))]
fn ordinary(text: &str) -> Option<String> {
    let rest = text.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    (rest.as_bytes().get(1) == Some(&b':')).then(|| rest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A session trusts its folder, the project of each config in a `.smllm`
    // folder, and the recorded folders, with every folder below them, by
    // their canonical paths.
    // sokf-tests: CLI-16_AC-4
    // sokf-tests: CLI-16_AC-5
    #[test]
    fn a_session_trusts_its_folders_and_the_folders_below_them() {
        let d = crate::test_support::temp_dir("trust");
        for sub in [
            "project/.smllm",
            "project/wt/a",
            "cwd",
            "clone/x",
            "other",
            "user",
            "with space",
        ] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        let config = smllm_format::system_path_text(&d.join("project/.smllm/config.toml"));
        let user = smllm_format::system_path_text(&d.join("user/config.toml"));
        let cwd = smllm_format::system_path_text(&d.join("cwd"));
        let t = Trust::new(
            &cwd,
            &[config, user],
            &[],
            Ok(vec![d.join("clone"), d.join("gone")]),
        );
        for ok in [
            "project",
            "project/wt/a",
            "cwd",
            "clone/x",
            "project/wt/a/../..",
        ] {
            let full = t.check(&d.join(ok)).unwrap();
            assert_eq!(full, canonical(&d.join(ok)).unwrap(), "{ok}");
        }
        let other = canonical(&d.join("other")).unwrap();
        let shown = smllm_format::path_text(&other);
        assert_eq!(
            t.check(&d.join("cwd/../other")).unwrap_err(),
            format!(
                "{shown} is not a trusted folder; the user can trust it with smllm trust {shown}"
            )
        );
        // A path with a space is quoted in the command.
        let spaced = smllm_format::path_text(&canonical(&d.join("with space")).unwrap());
        let e = t.check(&d.join("with space")).unwrap_err();
        let quoted = if cfg!(windows) {
            format!("\"{spaced}\"")
        } else {
            format!("'{spaced}'")
        };
        assert!(e.ends_with(&format!("smllm trust {quoted}")), "{e}");
        // The user config's folder isn't a project.
        assert!(t.check(&d.join("user")).is_err());
        let e = t.check(&d.join("nope")).unwrap_err();
        assert!(e.ends_with("nope is not a folder that exists"), "{e}");
        std::fs::write(d.join("cwd/notes.md"), "x").unwrap();
        let e = t.check(&d.join("cwd/notes.md")).unwrap_err();
        assert!(e.ends_with("notes.md is not a folder"), "{e}");
        // The directory trait resolves against the base, with `/` between
        // the components of the path that it returns.
        let session = Session::default();
        let base = smllm_format::system_path_text(&d.join("project"));
        assert_eq!(
            t.admit(&session, &base, "wt/a").unwrap(),
            smllm_format::path_text(&canonical(&d.join("project/wt/a")).unwrap())
        );
        assert!(t.admit(&session, &base, "../other").is_err());
        // A trust of nothing admits nothing.
        assert!(Trust::default().check(&d.join("cwd")).is_err());
        // Recorded folders that can't be read trust nothing, and each
        // refusal says why, while the session's own folders stay trusted.
        let t = Trust::new(
            &cwd,
            &[],
            &[],
            Err("trusted.toml: it isn't valid TOML".into()),
        );
        assert!(t.check(&d.join("cwd")).is_ok());
        let e = t.check(&d.join("clone")).unwrap_err();
        assert!(
            e.ends_with(", after fixing the trusted folders: trusted.toml: it isn't valid TOML"),
            "{e}"
        );
        std::fs::remove_dir_all(d).ok();
    }

    // A session trusts the folder of each machine file, with every folder
    // below it, even outside every project, but neither the folder above it
    // nor another folder in that one. A machine whose folder doesn't exist
    // when the trust is built gives no folder.
    // sokf-tests: CLI-16_AC-6
    #[test]
    fn a_session_trusts_the_folder_of_each_machine_file() {
        let d = crate::test_support::temp_dir("trust-machine");
        for sub in ["user/review/scripts", "user/other", "cwd"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        let user = smllm_format::system_path_text(&d.join("user/config.toml"));
        let t = Trust::new(
            &smllm_format::system_path_text(&d.join("cwd")),
            &[user],
            &[
                d.join("user/review/review.smllm.yaml"),
                d.join("user/gone/gone.smllm.yaml"),
            ],
            Ok(Vec::new()),
        );
        for ok in ["user/review", "user/review/scripts"] {
            assert!(t.check(&d.join(ok)).is_ok(), "{ok}");
        }
        for no in ["user", "user/other"] {
            assert!(t.check(&d.join(no)).is_err(), "{no}");
        }
        // The missing machine's folder, created after the trust was built,
        // isn't trusted.
        std::fs::create_dir_all(d.join("user/gone")).unwrap();
        assert!(t.check(&d.join("user/gone")).is_err());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_verbatim_path_reads_in_its_ordinary_form() {
        assert_eq!(ordinary(r"\\?\C:\work").as_deref(), Some(r"C:\work"));
        assert_eq!(
            ordinary(r"\\?\UNC\srv\data\proj").as_deref(),
            Some(r"\\srv\data\proj")
        );
        assert_eq!(ordinary(r"\\?\Volume{x}\a"), None);
        assert_eq!(ordinary("/home/u"), None);
    }

    #[test]
    fn a_path_is_quoted_for_the_shell_when_it_needs_it() {
        assert_eq!(shell_arg("/home/u/w-1_x.y:z~"), "/home/u/w-1_x.y:z~");
        if !cfg!(windows) {
            assert_eq!(shell_arg("/a&b"), "'/a&b'");
            assert_eq!(shell_arg("/x/$HOME y"), "'/x/$HOME y'");
            assert_eq!(shell_arg("/it's"), r"'/it'\''s'");
        }
    }

    // A symbolic link can't lead out of a trusted folder.
    // Unix only: creating a symbolic link on Windows needs a privilege.
    // sokf-tests: CLI-16_AC-5
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_a_trusted_folder_is_refused() {
        let d = crate::test_support::temp_dir("trust-link");
        std::fs::create_dir_all(d.join("cwd")).unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        std::os::unix::fs::symlink(d.join("other"), d.join("cwd/link")).unwrap();
        let t = Trust::new(
            &smllm_format::system_path_text(&d.join("cwd")),
            &[],
            &[],
            Ok(Vec::new()),
        );
        assert!(t.check(&d.join("cwd/link")).is_err());
        std::fs::remove_dir_all(d).ok();
    }
}
