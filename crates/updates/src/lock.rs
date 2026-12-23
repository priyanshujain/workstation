use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

pub struct Lock(Value);

pub struct RootInput<'a> {
    pub name: &'a str,
    pub original: &'a Value,
    pub locked: &'a Value,
}

impl Lock {
    pub fn read(flake: &Path) -> Result<Self> {
        let path = flake.join("flake.lock");
        let raw = std::fs::read(&path).with_context(|| {
            format!(
                "could not read {}; checking inputs needs a local flake",
                path.display()
            )
        })?;
        Ok(Self(serde_json::from_slice(&raw).with_context(|| {
            format!("could not parse {}", path.display())
        })?))
    }

    pub fn root_inputs(&self) -> impl Iterator<Item = RootInput<'_>> {
        let nodes = &self.0["nodes"];
        let root = self.0["root"].as_str().unwrap_or("root");
        nodes[root]["inputs"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(move |(name, node)| {
                let node = &nodes[node.as_str()?];
                Some(RootInput {
                    name,
                    original: &node["original"],
                    locked: &node["locked"],
                })
            })
    }
}

impl RootInput<'_> {
    pub fn revision(&self) -> String {
        revision(self.locked)
    }
}

pub fn revision(locked: &Value) -> String {
    let hash = || locked["narHash"].as_str().unwrap_or_default();
    locked["rev"]
        .as_str()
        .unwrap_or_else(|| hash().trim_start_matches("sha256-"))
        .to_string()
}
