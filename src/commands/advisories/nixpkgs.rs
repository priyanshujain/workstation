use std::collections::BTreeMap;
use std::io::BufReader;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::super::{deadline, outdated};
use super::CURL_LIMIT;

const BUFFER: usize = 1 << 16;

#[derive(Deserialize)]
struct Index {
    packages: BTreeMap<String, Package>,
}

#[derive(Deserialize)]
struct Package {
    pname: Option<String>,
    version: Option<String>,
}

pub struct Offers(BTreeMap<String, Vec<String>>);

impl Offers {
    pub fn fetch(flake: &str) -> Result<Self> {
        let channels = outdated::nixpkgs_channels(flake)?;
        if channels.is_empty() {
            bail!("the flake follows no nixpkgs channel");
        }
        let mut offers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for channel in channels {
            for package in index(&channel)?.packages.into_values() {
                if let (Some(name), Some(version)) = (package.pname, package.version) {
                    offers.entry(name).or_default().push(version);
                }
            }
        }
        Ok(Self(offers))
    }

    pub fn versions(&self, package: &str) -> Option<&[String]> {
        self.0.get(package).map(Vec::as_slice)
    }
}

fn index(channel: &str) -> Result<Index> {
    let url = format!("https://channels.nixos.org/{channel}/packages.json.br");
    let mut command = Command::new("curl");
    command
        .args(["--disable", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "60"])
        .arg(&url);
    let out = deadline::run(&mut command, CURL_LIMIT)?;
    if !out.status.success() {
        bail!("{url}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let json = brotli_decompressor::Decompressor::new(out.stdout.as_slice(), BUFFER);
    serde_json::from_reader(BufReader::with_capacity(BUFFER, json))
        .with_context(|| format!("{url} is not a package index"))
}
