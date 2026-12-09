//! The trusted folders: the canonical paths recorded by `smllm trust`, in
//! `trusted.toml` of the user's state folder (CLI-16, STORE-1).

use std::path::PathBuf;

use smllm_core::host::HostError;

use crate::store::{FsStore, other, write};

/// The file of the trusted folders, in the user's state folder.
const FILE: &str = "trusted.toml";

/// The comment at the top of the file.
const HEADER: &str = "# The folders in which smllm runs the commands of a state machine, with every\n\
                      # folder below them. `smllm trust DIR` adds a folder, and\n\
                      # `smllm trust --untrust DIR` removes it.\n";

impl FsStore {
    fn trusted_path(&self) -> PathBuf {
        self.user.join(FILE)
    }

    /// The trusted folders, in the order of the file, or none without a
    /// file.
    pub fn trusted(&self) -> Result<Vec<PathBuf>, HostError> {
        let path = self.trusted_path();
        let Some(text) = agent_harness_adapter_core::fs::read_text(&path).map_err(other)? else {
            return Ok(Vec::new());
        };
        parse(&text).map_err(|why| other(format!("{}: {why}", smllm_format::path_text(&path))))
    }

    /// Write `folders` as the trusted folders, atomically.
    pub fn put_trusted(&self, folders: &[PathBuf]) -> Result<(), HostError> {
        write(&self.trusted_path(), &render(folders))
    }
}

/// The folders of the file's text.
fn parse(text: &str) -> Result<Vec<PathBuf>, String> {
    let doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| format!("it isn't valid TOML: {}", e.message()))?;
    let Some(item) = doc.get("folders") else {
        return Ok(Vec::new());
    };
    let array = item
        .as_array()
        .ok_or_else(|| "folders isn't an array".to_string())?;
    array
        .iter()
        .map(|v| {
            v.as_str()
                .map(PathBuf::from)
                .ok_or_else(|| "folders contains a value that isn't a string".to_string())
        })
        .collect()
}

/// The file's text for `folders`.
fn render(folders: &[PathBuf]) -> String {
    let mut array = toml_edit::Array::new();
    for f in folders {
        array.push(smllm_format::system_path_text(f));
    }
    for v in array.iter_mut() {
        v.decor_mut().set_prefix("\n    ");
    }
    array.set_trailing("\n");
    array.set_trailing_comma(true);
    let mut doc = toml_edit::DocumentMut::new();
    doc["folders"] = toml_edit::value(array);
    format!("{HEADER}{doc}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: CLI-16_AC-1
    #[test]
    fn the_folders_round_trip_and_a_bad_file_is_an_error() {
        let d = crate::test_support::temp_dir("trusted");
        let s = FsStore::new(d.clone(), Default::default());
        assert!(s.trusted().unwrap().is_empty());
        let folders = vec![d.join("a"), d.join("b \"c\"")];
        s.put_trusted(&folders).unwrap();
        assert_eq!(s.trusted().unwrap(), folders);
        let text = std::fs::read_to_string(d.join(FILE)).unwrap();
        assert!(text.starts_with("# The folders"), "{text}");
        s.put_trusted(&[]).unwrap();
        assert!(s.trusted().unwrap().is_empty());
        for bad in ["folders = [", "folders = 1", "folders = [1]"] {
            std::fs::write(d.join(FILE), bad).unwrap();
            let e = s.trusted().unwrap_err().to_string();
            assert!(e.contains("trusted.toml: "), "{e}");
        }
        std::fs::write(d.join(FILE), "# nothing yet\n").unwrap();
        assert!(s.trusted().unwrap().is_empty());
        std::fs::remove_dir_all(d).ok();
    }
}
