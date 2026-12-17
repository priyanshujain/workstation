use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use wsctl_core::privilege::confirm;

use super::default_apps::workspace;

const SYSTEM_STORE: &str = "/Library/Application Support/com.apple.TCC/TCC.db";
const LOCAL_NETWORK: &str = "/Library/Preferences/com.apple.networkextension.plist";
const REGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
const ALLOWED: i64 = 2;

const LISTS: &[(&str, &[&str])] = &[
    ("automation", &["AppleEvents"]),
    ("calendars", &["Calendar"]),
    ("camera", &["Camera"]),
    ("contacts", &["AddressBook"]),
    (
        "files",
        &[
            "SystemPolicyDesktopFolder",
            "SystemPolicyDocumentsFolder",
            "SystemPolicyDownloadsFolder",
            "SystemPolicyNetworkVolumes",
            "SystemPolicyRemovableVolumes",
            "SystemPolicyAppData",
        ],
    ),
    ("media", &["MediaLibrary"]),
    ("microphone", &["Microphone"]),
    ("photos", &["Photos", "PhotosAdd"]),
    ("reminders", &["Reminders"]),
];

#[derive(Deserialize)]
struct Row {
    service: String,
    client: String,
    client_type: i64,
    auth_value: i64,
}

pub struct Holder {
    pub client: String,
    allowed: Vec<String>,
    denied: Vec<String>,
    is_path: bool,
    pub gone: bool,
}

impl Holder {
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.allowed.is_empty() {
            parts.push(format!("allowed {}", self.allowed.join(", ")));
        }
        if !self.denied.is_empty() {
            parts.push(format!("off {}", self.denied.join(", ")));
        }
        format!("{}: {}", self.client, parts.join("; "))
    }

    pub fn clearable(&self) -> bool {
        self.gone && !self.is_path
    }
}

pub fn holders() -> Result<Vec<Holder>> {
    let output = Command::new("/usr/bin/sqlite3")
        .args(["-readonly", "-json", SYSTEM_STORE])
        .arg("select service, client, client_type, auth_value from access order by client, service")
        .output()
        .context("could not start sqlite3")?;
    ensure!(
        output.status.success(),
        "could not read {SYSTEM_STORE}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    if output.stdout.is_empty() {
        return Ok(Vec::new());
    }
    Ok(group(serde_json::from_slice(&output.stdout)?, &gone))
}

fn group(rows: Vec<Row>, gone: &dyn Fn(&str, bool) -> bool) -> Vec<Holder> {
    let mut holders: BTreeMap<(bool, String), Holder> = BTreeMap::new();
    for row in rows {
        let is_path = row.client_type == 1;
        let holder = holders
            .entry((is_path, row.client.clone()))
            .or_insert_with(|| Holder {
                gone: gone(&row.client, is_path),
                client: row.client,
                allowed: Vec::new(),
                denied: Vec::new(),
                is_path,
            });
        let service = row.service.trim_start_matches("kTCCService").to_string();
        if row.auth_value == ALLOWED {
            holder.allowed.push(service);
        } else {
            holder.denied.push(service);
        }
    }
    holders.into_values().collect()
}

fn gone(client: &str, is_path: bool) -> bool {
    if is_path {
        return matches!(Path::new(client).try_exists(), Ok(false));
    }
    !client.starts_with("com.apple.")
        && !workspace::app_path(client).is_some_and(|path| path.exists())
}

fn local_network() -> Result<BTreeSet<String>> {
    let archive = plist::Value::from_file(LOCAL_NETWORK)
        .with_context(|| format!("could not read {LOCAL_NETWORK}"))?;
    let objects = archive
        .as_dictionary()
        .and_then(|root| root.get("$objects"))
        .and_then(plist::Value::as_array)
        .context("unexpected Local Network format")?;
    let resolve = |value: &plist::Value| -> Option<plist::Value> {
        match value {
            plist::Value::Uid(uid) => objects.get(usize::try_from(uid.get()).ok()?).cloned(),
            other => Some(other.clone()),
        }
    };
    Ok(objects
        .iter()
        .filter_map(plist::Value::as_dictionary)
        .filter(|rule| {
            rule.get("MulticastPreferenceSet").and_then(resolve)
                == Some(plist::Value::Boolean(true))
        })
        .filter_map(|rule| {
            resolve(rule.get("SigningIdentifier")?)?
                .into_string()
                .map(|id| without_team(&id).to_string())
                .filter(|id| names_an_app(id) && gone(id, false))
        })
        .collect())
}

fn without_team(id: &str) -> &str {
    match id.split_once('.') {
        Some((team, rest))
            if team.len() == 10
                && team
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) =>
        {
            rest
        }
        _ => id,
    }
}

fn names_an_app(id: &str) -> bool {
    id.split('.').count() >= 3 && id.split('.').all(|part| !part.is_empty())
}

pub fn list() -> Result<()> {
    let (gone, live): (Vec<_>, Vec<_>) = holders()?.into_iter().partition(|holder| holder.gone);
    for holder in &live {
        println!("{}", holder.describe());
    }
    if !gone.is_empty() {
        println!("\nno longer installed, `wsctl permissions clean` clears the apps:");
        for holder in &gone {
            println!("  {}", holder.describe());
        }
    }
    let network = local_network()?;
    if !network.is_empty() {
        println!("\nstill listed under Local Network, which macOS gives no way to clear:");
        for id in network {
            println!("  {id}");
        }
    }
    println!("\nmacOS hides who holds {}.", list_names());
    Ok(())
}

pub fn clean(yes: bool) -> Result<()> {
    let visible: Vec<_> = holders()?.into_iter().filter(Holder::clearable).collect();
    for holder in &visible {
        println!("{}", holder.describe());
    }
    let mut ids: BTreeSet<String> = visible.into_iter().map(|holder| holder.client).collect();
    ids.extend(local_network()?);
    if ids.is_empty() {
        println!("no removed app holds a permission");
        return Ok(());
    }
    if !confirm(
        yes,
        &format!("clear every permission of {} removed apps?", ids.len()),
    )? {
        return Ok(());
    }
    let mut failed = Vec::new();
    for id in &ids {
        match forget(id) {
            Ok(()) => println!("cleared {id}"),
            Err(error) => {
                println!("{id}: {error:#}");
                failed.push(id.as_str());
            }
        }
    }
    ensure!(failed.is_empty(), "not cleared: {}", failed.join(", "));
    Ok(())
}

pub fn reset(names: &[String], yes: bool) -> Result<()> {
    let services = services(names)?;
    let question = format!(
        "clear the whole {} list? Every app on it asks again when it next needs access.",
        names.join(" and ")
    );
    if !confirm(yes, &question)? {
        return Ok(());
    }
    for service in services {
        tccutil(service, None)?;
        println!("cleared {service}");
    }
    Ok(())
}

fn services(names: &[String]) -> Result<Vec<&'static str>> {
    let mut found = Vec::new();
    for name in names {
        let Some((_, services)) = LISTS.iter().find(|(list, _)| list == name) else {
            bail!(
                "no permission list named {name}; there are {}",
                list_names()
            );
        };
        found.extend_from_slice(services);
    }
    Ok(found)
}

fn list_names() -> String {
    let names: Vec<_> = LISTS.iter().map(|(name, _)| *name).collect();
    names.join(", ")
}

fn forget(id: &str) -> Result<()> {
    let placeholder = Placeholder::install(id)?;
    let mut outcome = tccutil("All", Some(id));
    for _ in 0..5 {
        if outcome.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        outcome = tccutil("All", Some(id));
    }
    drop(placeholder);
    outcome
}

fn tccutil(service: &str, id: Option<&str>) -> Result<()> {
    let output = Command::new("/usr/bin/tccutil")
        .args(["reset", service])
        .args(id)
        .output()
        .context("could not start tccutil")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

struct Placeholder(PathBuf);

impl Placeholder {
    fn install(id: &str) -> Result<Self> {
        let app = dirs::home_dir()
            .context("no home folder")?
            .join("Applications/Permission Cleanup.app");
        let contents = app.join("Contents");
        let _ = std::fs::remove_dir_all(&app);
        std::fs::create_dir_all(contents.join("MacOS"))?;
        let placeholder = Self(app);
        let mut info = plist::Dictionary::new();
        for (key, value) in [
            ("CFBundleIdentifier", id),
            ("CFBundleExecutable", "placeholder"),
            ("CFBundlePackageType", "APPL"),
            ("CFBundleName", "Permission Cleanup"),
        ] {
            info.insert(key.into(), value.into());
        }
        plist::Value::Dictionary(info).to_file_xml(contents.join("Info.plist"))?;
        std::fs::copy("/usr/bin/true", contents.join("MacOS/placeholder"))?;
        let registered = Command::new(REGISTER)
            .arg("-f")
            .arg(&placeholder.0)
            .output()?;
        ensure!(
            registered.status.success(),
            "macOS refused the placeholder app"
        );
        Ok(placeholder)
    }
}

impl Drop for Placeholder {
    fn drop(&mut self) {
        let _ = Command::new(REGISTER).arg("-u").arg(&self.0).output();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(client: &str, client_type: i64, service: &str, auth_value: i64) -> Row {
        Row {
            service: format!("kTCCService{service}"),
            client: client.into(),
            client_type,
            auth_value,
        }
    }

    #[test]
    fn only_removed_apps_are_cleared_never_installed_ones_or_bare_programs() {
        let holders = group(
            vec![
                row("ai.krisp.krispMac", 0, "Accessibility", 2),
                row("ai.krisp.krispMac", 0, "ScreenCapture", 0),
                row("com.superlogical.rex.server", 0, "SystemPolicyAllFiles", 2),
                row("/Users/me/go/bin/obk", 1, "SystemPolicyAllFiles", 0),
            ],
            &|client, _| client != "com.superlogical.rex.server",
        );

        let cleared: Vec<_> = holders
            .iter()
            .filter(|holder| holder.clearable())
            .map(Holder::describe)
            .collect();
        assert_eq!(
            cleared,
            ["ai.krisp.krispMac: allowed Accessibility; off ScreenCapture"]
        );
        assert_eq!(holders.iter().filter(|holder| holder.gone).count(), 2);
    }

    #[test]
    fn a_misspelled_list_clears_nothing() {
        assert!(services(&["contacts".into(), "contcats".into()]).is_err());
    }
}
