use std::process::Command;
use std::time::Duration;

use anyhow::{Result, bail};
use updates::Package;

use super::super::deadline;

const LIMIT: Duration = Duration::from_secs(300);
const NOTHING_NEW: &str = "No new software available";

pub fn check() -> Result<Vec<Package>> {
    let out = deadline::run(
        Command::new("/usr/sbin/softwareupdate").arg("--list"),
        LIMIT,
    )?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let messages = String::from_utf8_lossy(&out.stderr);
    let offered: Vec<(&str, &str)> = listing.lines().filter_map(offer).collect();
    if offered.is_empty() && !(messages.contains(NOTHING_NEW) || listing.contains(NOTHING_NEW)) {
        let reason = messages.lines().chain(listing.lines()).last();
        bail!("softwareupdate: {}", reason.unwrap_or("no answer").trim());
    }
    if offered.is_empty() {
        return Ok(Vec::new());
    }
    let present = deadline::output("/usr/bin/sw_vers", &["-productVersion"], LIMIT)?;
    Ok(offered
        .into_iter()
        .map(|(title, version)| Package {
            name: title.to_string(),
            installed: if title.starts_with("macOS ") {
                present.trim().to_string()
            } else {
                "an older version".into()
            },
            latest: version.to_string(),
            action: Some("Install it in System Settings, General, Software Update".into()),
            app: None,
        })
        .collect())
}

fn offer(line: &str) -> Option<(&str, &str)> {
    let (title, rest) = line
        .trim()
        .strip_prefix("Title: ")?
        .split_once(", Version: ")?;
    Some((title, rest.split(',').next()?.trim()))
}

#[cfg(test)]
mod tests {
    use super::offer;

    #[test]
    fn an_offered_update_is_read_from_the_listing() {
        let line = "\tTitle: macOS 27.3.1, Version: 27.3.1, Size: 3023594KiB, Recommended: YES, Action: restart, ";
        assert_eq!(offer(line), Some(("macOS 27.3.1", "27.3.1")));
        assert_eq!(offer("* Label: macOS 27.3.1-26C91"), None);
    }
}
