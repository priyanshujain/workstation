use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub struct InstalledCommand {
    link: PathBuf,
    started: PathBuf,
}

impl InstalledCommand {
    pub fn running() -> Option<Self> {
        let name = std::env::args_os().next()?;
        Self::named(&name, &std::env::var_os("PATH").unwrap_or_default())
    }

    fn named(name: &OsStr, path: &OsStr) -> Option<Self> {
        let link = if Path::new(name).components().count() > 1 {
            std::path::absolute(name).ok()?
        } else {
            std::env::split_paths(path)
                .map(|folder| folder.join(name))
                .find(|file| file.is_file())?
        };
        let started = link.canonicalize().ok()?;
        Some(Self { link, started })
    }

    pub fn is_replaced(&self) -> bool {
        self.link
            .canonicalize()
            .is_ok_and(|now| now != self.started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_link_that_moves_to_another_file_counts_as_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        std::fs::write(file("old"), "").unwrap();
        std::fs::write(file("new"), "").unwrap();
        std::os::unix::fs::symlink(file("old"), file("wsctl")).unwrap();
        let linked = InstalledCommand::named("wsctl".as_ref(), folder.path().as_os_str()).unwrap();
        let built = InstalledCommand::named(file("old").as_os_str(), "".as_ref()).unwrap();

        std::fs::remove_file(file("wsctl")).unwrap();
        assert!(!linked.is_replaced());
        std::os::unix::fs::symlink(file("new"), file("wsctl")).unwrap();
        std::fs::write(file("old"), "rebuilt").unwrap();

        assert!(linked.is_replaced());
        assert!(!built.is_replaced());
    }
}
