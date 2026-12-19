use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const SHARED_MIME: &str = "/usr/share/mime";

pub fn declared() -> BTreeMap<String, String> {
    let list = wsctl_core::paths::config_home().join("mimeapps.list");
    defaults(&std::fs::read_to_string(list).unwrap_or_default())
}

pub fn extensions(types: &BTreeSet<&str>) -> BTreeMap<String, String> {
    let globs = std::fs::read_to_string(Path::new(SHARED_MIME).join("globs2")).unwrap_or_default();
    extensions_in(&globs, types)
}

pub fn description(content_type: &str) -> Option<String> {
    let file = Path::new(SHARED_MIME).join(format!("{content_type}.xml"));
    let text = std::fs::read_to_string(file).ok()?;
    let comment = text.split_once("<comment>")?.1.split_once("</comment>")?.0;
    let mut letters = comment.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

fn defaults(list: &str) -> BTreeMap<String, String> {
    list.lines()
        .skip_while(|line| line.trim() != "[Default Applications]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .filter_map(|(kind, apps)| {
            let app = apps.split(';').find(|app| !app.trim().is_empty())?;
            let app = app.trim().trim_end_matches(".desktop");
            Some((kind.trim().to_string(), app.to_string()))
        })
        .collect()
}

fn extensions_in(globs: &str, types: &BTreeSet<&str>) -> BTreeMap<String, String> {
    let mut best: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for line in globs.lines().filter(|line| !line.starts_with('#')) {
        let mut parts = line.splitn(4, ':');
        let (Some(weight), Some(kind), Some(glob)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let weight = weight.parse().unwrap_or(0);
        let Some(extension) = glob.strip_prefix("*.") else {
            continue;
        };
        if extension.contains(['*', '[', '?']) {
            continue;
        }
        let known = best.entry(extension.to_string()).or_default();
        if known.1.is_empty() || weight > known.0 {
            *known = (weight, kind.to_string());
        }
    }
    best.into_iter()
        .filter(|(_, (_, kind))| types.contains(kind.as_str()))
        .map(|(extension, (_, kind))| (extension, kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extension_belongs_to_its_heaviest_type_only() {
        let globs = "# c\n50:text/plain:*.txt\n80:text/x-log:*.log\n50:text/plain:*.log\n50:text/plain:read*me\n";
        let plain = extensions_in(globs, &BTreeSet::from(["text/plain"]));
        assert_eq!(plain.keys().collect::<Vec<_>>(), ["txt"]);
    }

    #[test]
    fn only_defaults_count_and_the_first_app_wins() {
        let list = "[Added Associations]\na/b=x.desktop\n[Default Applications]\ntext/plain=dev.zed.Zed.desktop;vim.desktop;\n[Removed Associations]\nc/d=y.desktop\n";
        assert_eq!(
            defaults(list),
            BTreeMap::from([("text/plain".to_string(), "dev.zed.Zed".to_string())])
        );
    }
}
