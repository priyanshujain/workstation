use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::snapshot::Snapshot;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub snapshot: Snapshot,
    pub combined_hour: Option<i64>,
    pub clock_jumped: bool,
}

pub fn load(path: &Path) -> Option<State> {
    let file = File::open(path).ok()?;
    serde_json::from_reader(BufReader::new(GzDecoder::new(file))).ok()
}

pub fn save(path: &Path, state: &State) -> Result<()> {
    let partial = path.with_extension("partial");
    write(&partial, state)
        .and_then(|()| Ok(std::fs::rename(&partial, path)?))
        .with_context(|| format!("failed to write {}", path.display()))
}

fn write(path: &Path, state: &State) -> Result<()> {
    let compressed = GzEncoder::new(File::create(path)?, Compression::fast());
    let mut buffered = BufWriter::with_capacity(64 * 1024, compressed);
    serde_json::to_writer(&mut buffered, state)?;
    buffered.flush()?;
    buffered
        .into_inner()
        .map_err(|error| error.into_error())?
        .finish()?;
    Ok(())
}
