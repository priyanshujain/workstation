use std::io::{Read, Seek, SeekFrom};

use worker::{Config, Places};

const LONGEST: u64 = 1 << 20;

pub fn read(name: &str) -> Result<String, String> {
    let places = Places::default();
    known(&places, name)?;
    let path = places.log(name);
    let mut file =
        std::fs::File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let length = file.metadata().map_or(0, |meta| meta.len());
    file.seek(SeekFrom::Start(length.saturating_sub(LONGEST)))
        .map_err(|error| error.to_string())?;
    let mut text = Vec::new();
    file.take(LONGEST)
        .read_to_end(&mut text)
        .map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

pub fn known(places: &Places, name: &str) -> Result<(), String> {
    let config = Config::load(&places.config).map_err(|error| format!("{error:#}"))?;
    if config.tasks.contains_key(name) {
        Ok(())
    } else {
        Err(format!("no job named {name}"))
    }
}
