use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::snapshot::Snapshot;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub snapshot: Snapshot,
    pub combined_hour: Option<i64>,
    pub clock_doubted_for_ns: Option<u64>,
}

pub fn load(path: &Path) -> Option<State> {
    let contents = std::fs::read(path).ok()?;
    let encoded = contents.strip_prefix(&layout_fingerprint())?;
    postcard::from_bytes(encoded).ok()
}

pub fn save(path: &Path, state: &State) -> Result<()> {
    let contents = [&layout_fingerprint()[..], &postcard::to_stdvec(state)?].concat();
    let partial = path.with_extension("partial");
    std::fs::write(&partial, contents)
        .and_then(|()| std::fs::rename(&partial, path))
        .with_context(|| format!("failed to write {}", path.display()))
}

fn layout_fingerprint() -> [u8; 8] {
    let mut fingerprint = DefaultHasher::new();
    [
        include_str!("snapshot.rs"),
        include_str!("state.rs"),
        include_str!("row.rs"),
    ]
    .hash(&mut fingerprint);
    fingerprint.finish().to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_from_another_layout_or_a_cut_write_is_not_used() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state");
        let state = State {
            combined_hour: Some(7),
            ..State::default()
        };
        save(&path, &state).unwrap();
        assert_eq!(load(&path), Some(state));

        let mut contents = std::fs::read(&path).unwrap();
        std::fs::write(&path, &contents[..contents.len() - 1]).unwrap();
        assert_eq!(load(&path), None);
        contents[0] ^= 1;
        std::fs::write(&path, &contents).unwrap();
        assert_eq!(load(&path), None);
    }
}
