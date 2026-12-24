use std::collections::BTreeMap;

use crate::mcp_probe::Server;

pub fn expanded(server: &Server, variables: &BTreeMap<String, String>) -> (Server, Vec<String>) {
    let mut substituted = Vec::new();
    let mut expand = |text: &str| expand(text, variables, &mut substituted);
    let server = Server {
        command: expand(&server.command),
        args: server.args.iter().map(|arg| expand(arg)).collect(),
        env: server
            .env
            .iter()
            .map(|(name, value)| (name.clone(), expand(value)))
            .collect(),
    };
    (server, substituted)
}

fn expand(
    text: &str,
    variables: &BTreeMap<String, String>,
    substituted: &mut Vec<String>,
) -> String {
    let mut done = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        done.push_str(before);
        let Some((reference, following)) = after.split_once('}') else {
            done.push_str("${");
            rest = after;
            break;
        };
        let (name, default) = match reference.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (reference, None),
        };
        match variables.get(name).map(String::as_str).or(default) {
            Some(value) => {
                done.push_str(value);
                substituted.push(value.to_string());
            }
            None => done.push_str(&format!("${{{reference}}}")),
        }
        rest = following;
    }
    done + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_expand_the_way_claude_documents_them() {
        let variables = BTreeMap::from([
            ("SET".to_string(), "value".to_string()),
            ("EMPTY".to_string(), String::new()),
        ]);
        let text = "${SET} ${EMPTY:-unused} ${UNSET:-fallback} ${UNSET} ${open";

        assert_eq!(
            expand(text, &variables, &mut Vec::new()),
            "value  fallback ${UNSET} ${open"
        );
    }
}
