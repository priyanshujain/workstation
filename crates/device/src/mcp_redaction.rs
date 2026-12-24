use crate::mcp_probe::Server;

const ALWAYS_HIDDEN_LENGTH: usize = 4;
const HIDDEN: &str = "[hidden]";
const SEPARATORS: &str = ":/\\@?&=#\"'`{}[](),;<>|";

pub fn shown(line: &str, server: &Server, substituted: &[String]) -> Option<String> {
    let arguments = server.args.iter().filter_map(|arg| argument_value(arg));
    let environment: Vec<&str> = server.env.values().map(String::as_str).collect();
    let values = environment
        .iter()
        .copied()
        .chain(arguments)
        .chain(substituted.iter().map(String::as_str));

    let mut hidden = vec![false; line.len()];
    for secret in values.flat_map(with_pieces) {
        for (at, found) in line.match_indices(secret) {
            if found.len() >= ALWAYS_HIDDEN_LENGTH || stands_alone(line, at, found.len()) {
                hidden[at..at + found.len()].fill(true);
            }
        }
    }
    let shows_an_environment_value = environment
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .any(|value| {
            line.match_indices(value)
                .any(|(at, found)| hidden[at..at + found.len()].contains(&false))
        });
    let says_something = line
        .char_indices()
        .any(|(at, c)| !hidden[at] && c.is_alphanumeric());
    (says_something && !shows_an_environment_value).then(|| covered(line, &hidden))
}

fn argument_value(arg: &str) -> Option<&str> {
    if arg.starts_with("--") {
        arg.split_once(['=', ' ']).map(|(_, value)| value)
    } else {
        Some(arg)
    }
}

fn with_pieces(value: &str) -> Vec<&str> {
    let value = value.trim();
    let is_path = value.starts_with('/') || value.starts_with("~/");
    let pieces = value
        .split(|c: char| c.is_whitespace() || SEPARATORS.contains(c))
        .filter(|piece| !is_path && !piece.starts_with("--"));
    std::iter::once(value)
        .chain(pieces)
        .filter(|secret| !secret.is_empty())
        .collect()
}

fn stands_alone(line: &str, at: usize, length: usize) -> bool {
    !line[..at].ends_with(char::is_alphanumeric)
        && !line[at + length..].starts_with(char::is_alphanumeric)
}

fn covered(line: &str, hidden: &[bool]) -> String {
    let mut text = String::new();
    let mut covering = false;
    for (at, c) in line.char_indices() {
        if !hidden[at] {
            text.push(c);
        } else if !covering {
            text.push_str(HIDDEN);
        }
        covering = hidden[at];
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_shown(env: &str, args: &[&str], line: &str) -> String {
        let server = Server {
            command: "server".into(),
            args: args.iter().map(ToString::to_string).collect(),
            env: [("VALUE".to_string(), env.to_string())].into(),
        };
        shown(line, &server, &[]).unwrap_or_default()
    }

    #[test]
    fn parts_of_a_secret_stay_hidden_and_a_plain_error_stays_readable() {
        let url = "postgres://bob:hunter2pass@db/x";
        let header = r#"{"Authorization":"Bearer abcdef123456789"}"#;
        for (env, args, secret) in [
            (url, &[][..], "hunter2pass"),
            (header, &[], "abcdef123456789"),
            ("739", &[], "739"),
            ("739", &[], "code739"),
            ("", &["postgres://bob:hunter2@db/x"], "hunter2"),
            ("", &["--header=Bearer s3cr"], "s3cr"),
        ] {
            let line = line_shown(env, args, &format!("Error: rejected {secret} today"));
            assert!(!line.contains(secret), "{line}");
        }

        let error = "Error: Browser userDataDir is not supported in isolated mode.";
        let browser = [
            "--executable-path",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        assert_eq!(line_shown("/home/a/.cache/profile", &browser, error), error);
    }
}
