use crate::mcp_probe::Server;

const ALWAYS_HIDDEN_LENGTH: usize = 4;
const HIDDEN: &str = "[hidden]";
const SEPARATORS: &str = ":/\\@?&=#\"'`{}[](),;<>|";

pub fn shown(line: &str, server: &Server, substituted: &[String]) -> Option<String> {
    let environment = || server.env.values().map(String::as_str);
    let values = environment()
        .chain(server.args.iter().flat_map(|arg| argument_values(arg)))
        .chain(substituted.iter().map(String::as_str));

    let mut hidden = vec![false; line.len()];
    for secret in values.flat_map(with_pieces) {
        for (at, found) in line.match_indices(&secret) {
            if found.len() >= ALWAYS_HIDDEN_LENGTH || stands_alone(line, at, found.len()) {
                hidden[at..at + found.len()].fill(true);
            }
        }
    }
    for value in environment().flat_map(|value| with_decoded(value.trim())) {
        if value.is_empty() || value.len() >= ALWAYS_HIDDEN_LENGTH {
            continue;
        }
        for (at, found) in line.match_indices(&value) {
            hidden[words_around(line, at, found.len())].fill(true);
        }
    }
    let says_something = line
        .char_indices()
        .any(|(at, c)| !hidden[at] && c.is_alphanumeric());
    says_something.then(|| covered(line, &hidden))
}

fn argument_values(arg: &str) -> Vec<&str> {
    if arg.starts_with("--") {
        return arg
            .split_once(['=', ' '])
            .map(|(_, value)| value)
            .into_iter()
            .collect();
    }
    let attached = arg
        .strip_prefix('-')
        .and_then(|flags| flags.char_indices().nth(1).map(|(at, _)| &flags[at..]));
    std::iter::once(arg).chain(attached).collect()
}

fn with_pieces(value: &str) -> Vec<String> {
    let value = value.trim();
    let pieces = value
        .split(|c: char| c.is_whitespace() || SEPARATORS.contains(c))
        .filter(|piece| !piece.starts_with("--"))
        .filter(|piece| !is_plain_path(value) || piece.contains(|c: char| c.is_ascii_digit()));
    std::iter::once(value)
        .chain(pieces)
        .flat_map(with_decoded)
        .filter(|secret| !secret.is_empty())
        .collect()
}

fn is_plain_path(value: &str) -> bool {
    (value.starts_with('/') || value.starts_with("~/"))
        && !value.contains(['=', '?', '&', '@'])
        && !value.split_whitespace().any(|word| word.starts_with('-'))
}

fn with_decoded(text: &str) -> Vec<String> {
    let decoded = percent_decoded(text);
    if decoded == text {
        vec![decoded]
    } else {
        vec![text.to_string(), decoded]
    }
}

fn percent_decoded(text: &str) -> String {
    let mut decoded = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let escaped = after
            .get(..2)
            .filter(|digits| byte == b'%' && digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        decoded.push(escaped.unwrap_or(byte));
        rest = &after[if escaped.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn words_around(line: &str, at: usize, length: usize) -> std::ops::Range<usize> {
    let start = line[..at]
        .char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map_or(0, |(space, c)| space + c.len_utf8());
    let end = line[at + length..]
        .find(char::is_whitespace)
        .map_or(line.len(), |space| at + length + space);
    start..end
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
            (
                "",
                &["/usr/local/bin/server --api-key fakeKEY12345"],
                "fakeKEY12345",
            ),
            ("/mcp?key=fakeKEY12345", &[], "fakeKEY12345"),
            ("", &["/usr/local/bin/server fakeKEY12345"], "fakeKEY12345"),
            ("/run/x.sock:fakeKEY12345", &[], "fakeKEY12345"),
            ("/bot/fakeKEY12345/hook", &[], "fakeKEY12345"),
            ("postgres://bob:hunter%402pass@db/x", &[], "hunter@2pass"),
            ("", &["-phunter2pass"], "hunter2pass"),
        ] {
            let line = line_shown(env, args, &format!("Error: rejected {secret} today"));
            assert!(!line.contains(secret), "{line}");
        }

        assert_eq!(
            line_shown("1", &[], "listen EADDRINUSE 127.0.0.1:8081"),
            "listen EADDRINUSE [hidden]"
        );

        let error = "Error: Browser userDataDir is not supported in isolated mode.";
        let browser = [
            "--executable-path",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        assert_eq!(line_shown("/home/a/.cache/profile", &browser, error), error);
    }
}
