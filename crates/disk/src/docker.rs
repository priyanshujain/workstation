use std::path::Path;
use std::process::Command;

pub const ENGINE_DATA: &str = "/var/lib/docker";

pub fn build_cache_bytes() -> Option<u64> {
    if !cfg!(target_os = "linux") || !Path::new(ENGINE_DATA).exists() {
        return None;
    }
    let output = Command::new("docker")
        .args(["system", "df", "--format", "{{.Type}}\t{{.Reclaimable}}"])
        .env_remove("DOCKER_HOST")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| reclaimable(&String::from_utf8_lossy(&output.stdout)))?
}

fn reclaimable(listing: &str) -> Option<u64> {
    let size = listing
        .lines()
        .find_map(|line| line.strip_prefix("Build Cache\t"))?;
    bytes(size.split_whitespace().next()?)
}

fn bytes(size: &str) -> Option<u64> {
    let unit_at = size.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = size.split_at(unit_at);
    let scale = match unit {
        "B" => 1.0,
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * scale) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_build_cache_counts_and_an_unknown_unit_is_not_zero() {
        let listing = "Images\t16.62GB (65%)\nLocal Volumes\t16.71GB (78%)\nBuild Cache\t88.98GB\n";
        assert_eq!(reclaimable(listing), Some(88_980_000_000));
        assert_eq!(reclaimable("Build Cache\t61.5kB (99%)"), Some(61_500));
        assert_eq!(reclaimable("Build Cache\t3parsecs"), None);
        assert_eq!(reclaimable("Images\t1GB"), None);
    }
}
