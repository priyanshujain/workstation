use std::path::PathBuf;

const FILE_NAME: &str = "wsctl-defaults";

pub fn value(name: &str) -> Option<String> {
    let path = std::env::current_exe().ok()?.with_file_name(FILE_NAME);
    let content = std::fs::read_to_string(path).ok()?;
    content.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key == name && !value.is_empty()).then(|| value.to_string())
    })
}

pub fn path(name: &str) -> Option<PathBuf> {
    value(name).map(PathBuf::from)
}
