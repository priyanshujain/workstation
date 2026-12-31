use std::path::PathBuf;

const PRODUCT: &str = "workstation";

pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn config(file: &str) -> PathBuf {
    config_home().join(PRODUCT).join(file)
}

pub fn state_home() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}

pub fn state(name: &str) -> PathBuf {
    state_home().join(PRODUCT).join(name)
}

pub fn logs() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join("Library/Logs").join(PRODUCT)
    } else {
        state("logs")
    }
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}
