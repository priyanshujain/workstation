use std::path::Path;
use std::time::Duration;

use anyhow::Result;

use super::super::deadline;

pub const REMOVAL_CVE: &str = "CVE-2026-114820";
const REMOVED: [&str; 4] = [
    "emSign Root CA - G1",
    "emSign Root CA - G2",
    "emSign ECC Root CA - G3",
    "AAA Certificate Services",
];
const KEYTOOL_LIMIT: Duration = Duration::from_secs(20);

pub fn still_trusted(java: &Path) -> Result<bool> {
    let keytool = java.with_file_name("keytool");
    let listed = deadline::output(
        &keytool.to_string_lossy(),
        &["-list", "-v", "-cacerts", "-storepass", "changeit"],
        KEYTOOL_LIMIT,
    )?;
    Ok(REMOVED
        .iter()
        .any(|root| listed.contains(&format!("CN={root}"))))
}
