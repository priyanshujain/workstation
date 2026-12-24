use std::collections::BTreeMap;

use anyhow::Result;
use console::style;
use device::mcp_servers::{self, Outcome};

use super::advisories;

pub fn check() -> Result<()> {
    let mut variables: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let inherited = variables.remove("PATH").unwrap_or_default();
    variables.extend(advisories::login_variables());
    let path = match variables.remove("PATH") {
        Some(login) => format!("{login}:{inherited}"),
        None => inherited,
    };
    variables.insert("PATH".into(), path);
    for server in mcp_servers::check(variables)?.servers {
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
