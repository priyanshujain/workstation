use anyhow::Result;
use console::style;
use device::mcp_servers::{self, Outcome};

use super::advisories;

pub fn check() -> Result<()> {
    let mut search_path = std::ffi::OsString::new();
    if let Some(login) = advisories::login_path() {
        search_path.push(login);
        search_path.push(":");
    }
    search_path.push(std::env::var_os("PATH").unwrap_or_default());
    for server in mcp_servers::check(search_path)?.servers {
        let (mark, said) = match server.outcome {
            Outcome::Healthy => (style("✓").green(), "answers initialize".into()),
            Outcome::Failed { reason } => (style("×").red(), reason),
            Outcome::Silent { seconds } => {
                (style("×").red(), format!("no answer within {seconds}s"))
            }
        };
        println!("{mark} {:<14} {said}", server.name);
    }
    Ok(())
}
