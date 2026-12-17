use std::path::{Path, PathBuf};

pub fn resolve(declared: &str) -> Option<PathBuf> {
    let mut found = PathBuf::from("/");
    for part in declared.split('/').filter(|part| !part.is_empty()) {
        match part.split_once('*') {
            None => found.push(part),
            Some((prefix, suffix)) => found = newest(&found, prefix, suffix)?,
        }
    }
    Some(found)
}

fn newest(parent: &Path, prefix: &str, suffix: &str) -> Option<PathBuf> {
    std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
            Some((numbers(version)?, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_versioned_folder_resolves_to_the_newest_release_not_the_last_by_name() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "DataGrip2026.3",
            "DataGrip2026.10",
            "DataGrip2026.2-backup",
            "GoLand2027.1",
        ] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let declared = format!("{}/DataGrip*/consoles", dir.path().display());

        assert_eq!(
            resolve(&declared),
            Some(dir.path().join("DataGrip2026.10/consoles"))
        );
        assert_eq!(resolve(&format!("{}/Rider*/x", dir.path().display())), None);
    }
}
