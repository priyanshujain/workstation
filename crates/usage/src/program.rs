use std::path::{Component, Path};

use crate::snapshot::Program;

const COMPONENT_BUNDLES: [&str; 5] = ["framework", "xpc", "appex", "dext", "plugin"];

pub fn named(path: &Path) -> Program {
    let folders: Vec<&str> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let is_version = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_digit() || ".-_".contains(c))
    };
    let name = folders
        .iter()
        .rev()
        .find(|name| !is_version(name) && !["versions", "bin"].contains(name))
        .copied()
        .unwrap_or_default();
    let name = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix("-wrapped"))
        .unwrap_or(name);
    let extension = |folder: &str| {
        folder
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
    };
    Program {
        name: name.to_string(),
        bundle: folders
            .iter()
            .find_map(|folder| folder.strip_suffix(".app"))
            .map(str::to_string),
        component: folders.iter().any(|folder| {
            extension(folder).is_some_and(|kind| COMPONENT_BUNDLES.contains(&kind.as_str()))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_a_program_or_bundle_name_without_its_folders() {
        let name = |path: &str| named(Path::new(path)).label().to_string();
        assert_eq!(
            name("/home/me/.local/share/claude/versions/2.1.351"),
            "claude"
        );
        assert_eq!(name("/nix/store/abc-tool/bin/.tool-wrapped"), "tool");
        assert_eq!(
            name("/Applications/Outer.app/Contents/Helpers/Inner.app/Contents/MacOS/Inner"),
            "Outer"
        );
    }
}
