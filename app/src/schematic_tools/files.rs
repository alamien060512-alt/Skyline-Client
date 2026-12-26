//! Finding, reading and writing schematic files.

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use schematics::Schematic;

/// Largest compressed file read.
const MAX_FILE_BYTES: u64 = 64 << 20;
/// Most files one folder lists.
const MAX_FILES: usize = 1_000;
const MAX_NAME_BYTES: usize = 64;

/// The schematics directly inside `directories`, by name; an earlier folder's file wins.
pub(super) fn list(directories: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| schematics::is_schematic_path(path) && path.is_file())
            .filter(|path| {
                !found
                    .iter()
                    .any(|known| known.file_name() == path.file_name())
            })
            .take(MAX_FILES)
            .collect();
        files.sort();
        found.extend(files);
    }
    found
}

/// Reads the listed file called `name`, with or without its extension.
pub(super) fn load(directories: &[PathBuf], name: &str) -> Result<Schematic> {
    let files = list(directories);
    let matches = |part: fn(&Path) -> Option<&std::ffi::OsStr>| {
        files.iter().find(|path| {
            part(path)
                .and_then(|part| part.to_str())
                .is_some_and(|part| part.eq_ignore_ascii_case(name))
        })
    };
    let path = matches(Path::file_name)
        .or_else(|| matches(Path::file_stem))
        .with_context(|| format!("no schematic is called {name}"))?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        bail!("the file is larger than {} MB", MAX_FILE_BYTES >> 20);
    }
    let mut schematic = schematics::read(&bytes)?;
    if schematic.name.is_empty() {
        name.clone_into(&mut schematic.name);
    }
    Ok(schematic)
}

/// Whether `name` is a plain file name on every platform.
pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
}

/// Writes a new `.litematic`, never replacing a file.
pub(super) fn save(directory: &Path, schematic: &Schematic, now_millis: i64) -> Result<PathBuf> {
    let bytes = schematics::write_litematic(schematic, now_millis)?;
    fs::create_dir_all(directory)?;
    let path = directory.join(format!("{}.litematic", schematic.name));
    let mut file =
        File::create_new(&path).with_context(|| format!("cannot create {}", path.display()))?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error).context("cannot write the schematic");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use schematics::{BlockState, Region};

    fn schematic(name: &str) -> Schematic {
        let palette = vec![BlockState::parse("minecraft:stone").unwrap()];
        Schematic {
            name: name.into(),
            author: String::new(),
            description: String::new(),
            regions: vec![Region::new("a".into(), [0; 3], [1; 3], palette, vec![0]).unwrap()],
        }
    }

    #[test]
    fn saved_files_list_and_load_by_either_name_and_are_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let directories = [root.path().join("own"), root.path().join("missing")];
        save(&directories[0], &schematic("My House"), 0).unwrap();
        assert!(save(&directories[0], &schematic("My House"), 0).is_err());
        assert_eq!(list(&directories).len(), 1);
        for name in ["my house", "My House.litematic"] {
            assert_eq!(load(&directories, name).unwrap().name, "My House");
        }
        fs::write(root.path().join("secret.schem"), b"x").unwrap();
        assert!(load(&directories, "../secret").is_err());
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        assert!(valid_name("Base 2_final-v3"));
        for name in ["", "../a", "a/b", "a\\b", "C:", " a", "a.b"] {
            assert!(!valid_name(name), "{name}");
        }
    }
}
