use serde::Deserialize;

pub fn config<T: for<'de> Deserialize<'de> + Default>(name: &str, problems: &mut Vec<String>) -> T {
    let path = wsctl_core::paths::config(name);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return T::default();
    };
    serde_json::from_str(&raw).unwrap_or_else(|error| {
        problems.push(format!("{} could not be read: {error}", path.display()));
        T::default()
    })
}
