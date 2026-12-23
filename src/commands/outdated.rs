mod configuration;
#[cfg(target_os = "macos")]
mod homebrew;
mod host;
mod inputs;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod pacman;

use std::path::PathBuf;
use std::sync::LazyLock;
use std::thread::ScopedJoinHandle;

use anyhow::{Result, anyhow};
use updates::{Package, Part, Pending};

use super::apply::Target;
use host::Host;
pub use inputs::nixpkgs_channels;

pub type Checked<T> = Result<(Vec<T>, Vec<String>)>;

pub fn run(target: &Target) -> Result<()> {
    super::updates::print_pending(&check(target));
    Ok(())
}

pub fn check(target: &Target) -> Pending {
    let checked_at = super::updates::now();
    let host = LazyLock::new(|| Host::evaluate(target).map_err(|error| format!("{error:#}")));
    std::thread::scope(|scope| {
        let configuration = scope.spawn(|| configuration::check(target, &host));
        let inputs = scope.spawn(|| inputs::check(&target.flake, &host));
        let packages = scope.spawn(|| packages(&host));
        Pending {
            checked_at: Some(checked_at),
            flake: Some(PathBuf::from(&target.flake)),
            configuration: Some(joined(configuration)),
            inputs: joined(inputs),
            packages: joined(packages),
        }
    })
}

pub fn joined<T>(check: ScopedJoinHandle<Checked<T>>) -> Part<Vec<T>> {
    check
        .join()
        .unwrap_or_else(|_| Err(anyhow!("the check crashed")))
        .into()
}

#[cfg(target_os = "macos")]
fn packages(_host: &Result<Host, String>) -> Checked<Package> {
    let (homebrew, system) = std::thread::scope(|scope| {
        let homebrew = scope.spawn(homebrew::check);
        (homebrew.join(), macos::check())
    });
    let (mut packages, mut skipped) = homebrew
        .unwrap_or_else(|_| Err(anyhow!("the check crashed")))
        .unwrap_or_else(|error| (Vec::new(), vec![format!("Homebrew: {error:#}")]));
    match system {
        Ok(found) => packages.extend(found),
        Err(error) => skipped.push(format!("macOS updates: {error:#}")),
    }
    Ok((packages, skipped))
}

#[cfg(target_os = "linux")]
fn packages(host: &Result<Host, String>) -> Checked<Package> {
    pacman::check(host)
}
