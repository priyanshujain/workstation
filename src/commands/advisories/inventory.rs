use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::super::deadline;

pub enum Product {
    Node,
    Python,
    Go,
    Rust,
    Java,
    Ruby,
}

pub struct Installed {
    pub product: Product,
    pub version: String,
    pub binary: Option<PathBuf>,
}

impl Installed {
    pub fn name(&self) -> String {
        product_name(&self.product).into()
    }

    pub fn nix_package(&self) -> Option<String> {
        let inside = self.binary.as_ref()?.strip_prefix("/nix/store").ok()?;
        let entry = inside.components().next()?.as_os_str().to_str()?;
        let (_, name) = entry.split_once('-')?;
        let version = name
            .match_indices('-')
            .find(|(at, _)| name[at + 1..].starts_with(|c: char| c.is_ascii_digit()))?;
        Some(name[..version.0].to_string())
    }

    pub fn release_line_depth(&self) -> usize {
        match self.product {
            Product::Node | Product::Java => 1,
            _ => 2,
        }
    }
}

fn product_name(product: &Product) -> &'static str {
    match product {
        Product::Node => "Node.js",
        Product::Python => "Python",
        Product::Go => "Go",
        Product::Rust => "Rust",
        Product::Java => "Java",
        Product::Ruby => "Ruby",
    }
}

const SHELL_LIMIT: Duration = Duration::from_secs(10);
const PROBE_LIMIT: Duration = Duration::from_secs(20);
const VARIABLES_START: &str = "<<workstation-variables>>";
const VARIABLES_END: &str = "<</workstation-variables>>";
const SHIM_PROGRAMS: &[&str] = &["mise", "rtx", "asdf", "volta-shim", "proto", "rustup"];

#[derive(Default)]
struct Found {
    installed: Vec<Installed>,
    skipped: Vec<String>,
}

impl Found {
    fn add(&mut self, product: Product, binary: Option<&Path>, probe: Result<String, String>) {
        match probe {
            Ok(version) => self.installed.push(Installed {
                product,
                version,
                binary: binary.and_then(|path| path.canonicalize().ok()),
            }),
            Err(reason) => self
                .skipped
                .push(format!("{}: {reason}", product_name(&product))),
        }
    }
}

pub fn find() -> (Vec<Installed>, Vec<String>) {
    let path = deadline::search_path();
    let mut found = Found::default();
    let tools = [
        (Product::Node, "node", "--version"),
        (Product::Python, "python3", "--version"),
        (Product::Java, "java", "-version"),
        (Product::Ruby, "ruby", "--version"),
    ];
    for (product, program, flag) in tools {
        if let Some(binary) = user_binary(&path, program) {
            found.add(product, Some(&binary), probe(&binary, &[flag]));
        }
    }
    if let Some(go) = user_binary(&path, "go") {
        found.add(Product::Go, Some(&go), go_version(&go));
    }
    for version in rust_versions(&path) {
        found.add(Product::Rust, None, version);
    }
    (found.installed, found.skipped)
}

pub fn login_path() -> Option<String> {
    login_variables()
        .remove("PATH")
        .filter(|path| !path.is_empty())
}

pub fn login_variables() -> BTreeMap<String, String> {
    let mut command = Command::new(login_shell());
    command
        .args([
            "-l",
            "-c",
            &format!(
                "printf '\\n%s\\0' '{VARIABLES_START}'; env -0; printf '%s' '{VARIABLES_END}'"
            ),
        ])
        .env_clear()
        .current_dir("/");
    for name in ["HOME", "USER", "LOGNAME", "TMPDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let Ok(out) = deadline::run(&mut command, SHELL_LIMIT) else {
        return BTreeMap::new();
    };
    listed_variables(&String::from_utf8_lossy(&out.stdout))
}

fn listed_variables(printed: &str) -> BTreeMap<String, String> {
    printed
        .rsplit_once(VARIABLES_START)
        .and_then(|(_, rest)| rest.split_once(VARIABLES_END))
        .map_or("", |(listed, _)| listed)
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn login_shell() -> OsString {
    // SAFETY: the passwd entry is copied out before any other libc call.
    let from_passwd = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        (!pw.is_null() && !(*pw).pw_shell.is_null())
            .then(|| OsStr::from_bytes(CStr::from_ptr((*pw).pw_shell).to_bytes()).to_owned())
    };
    from_passwd
        .filter(|shell| !shell.is_empty())
        .or_else(|| std::env::var_os("SHELL"))
        .unwrap_or_else(|| "/bin/sh".into())
}

fn user_binary(path: &OsString, program: &str) -> Option<PathBuf> {
    let binary = std::env::split_paths(path)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))?;
    (!shipped_with_macos(&binary)).then_some(binary)
}

fn shipped_with_macos(binary: &Path) -> bool {
    cfg!(target_os = "macos") && binary.starts_with("/usr/bin")
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn is_shim(binary: &Path) -> bool {
    let real = binary
        .canonicalize()
        .unwrap_or_else(|_| binary.to_path_buf());
    binary.components().any(|part| part.as_os_str() == "shims")
        || real.components().any(|part| part.as_os_str() == "shims")
        || real
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| SHIM_PROGRAMS.contains(&name))
}

fn probe(binary: &Path, args: &[&str]) -> Result<String, String> {
    if is_shim(binary) {
        return Err(format!(
            "{} is a version manager shim, which may install on first use",
            binary.display()
        ));
    }
    let mut command = Command::new(binary);
    command
        .args(args)
        .current_dir("/")
        .env("GOTOOLCHAIN", "local");
    let out = deadline::run(&mut command, PROBE_LIMIT).map_err(|error| format!("{error:#}"))?;
    if !out.status.success() {
        return Err(format!(
            "{} {} failed with {}",
            binary.display(),
            args.join(" "),
            out.status
        ));
    }
    let text = [out.stdout, out.stderr].concat();
    String::from_utf8_lossy(&text)
        .lines()
        .next()
        .and_then(version_in)
        .ok_or_else(|| format!("{} printed no version", binary.display()))
}

fn version_in(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|word| word.trim_matches('"'))
        .map(|word| word.strip_prefix("go").unwrap_or(word))
        .map(|word| word.strip_prefix('v').unwrap_or(word))
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))
        .map(|word| {
            word.chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '_'))
                .collect::<String>()
                .trim_end_matches('.')
                .to_string()
        })
}

fn go_version(go: &Path) -> Result<String, String> {
    let from_root = go
        .canonicalize()
        .ok()
        .and_then(|real| Some(real.parent()?.parent()?.join("VERSION")))
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|raw| version_in(raw.lines().next()?));
    from_root.map_or_else(|| probe(go, &["version"]), Ok)
}

fn rust_versions(path: &OsString) -> Vec<Result<String, String>> {
    let mut probes = Vec::new();
    if let Some(rustc) = user_binary(path, "rustc")
        && !is_shim(&rustc)
    {
        probes.push(probe(&rustc, &["--version"]));
    }
    let toolchains = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".rustup")))
        .map(|home| home.join("toolchains"));
    if let Some(Ok(entries)) = toolchains.map(std::fs::read_dir) {
        for entry in entries.flatten() {
            let rustc = entry.path().join("bin/rustc");
            if is_executable(&rustc) {
                probes.push(probe(&rustc, &["--version"]));
            }
        }
    }
    let (mut versions, failures): (Vec<_>, Vec<_>) = probes.into_iter().partition(Result::is_ok);
    versions.sort_by(|a, b| match (a, b) {
        (Ok(a), Ok(b)) => super::compare_versions(a, b),
        _ => std::cmp::Ordering::Equal,
    });
    versions.dedup();
    versions.extend(failures);
    versions
}
