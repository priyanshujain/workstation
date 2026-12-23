use std::cmp::Ordering;
use std::path::Path;

use wsctl_core::versions::compare_versions;

use crate::plist;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleVersion {
    short: String,
    build: Option<String>,
}

impl BundleVersion {
    pub fn read(app: &Path) -> Option<Self> {
        let info = plist::read(&app.join("Contents/Info.plist"))?;
        let text = |key: &str| {
            let value = info.get(key)?.as_str()?.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        let build = text("CFBundleVersion");
        Some(Self {
            short: text("CFBundleShortVersionString").or_else(|| build.clone())?,
            build,
        })
    }

    pub fn shown(&self) -> &str {
        self.longer_build().unwrap_or(&self.short)
    }

    pub fn reaches(&self, release: &str) -> Option<bool> {
        let (version, release_build) = match release.split_once(',') {
            Some((version, build)) => (version, Some(build)),
            None => (release, None),
        };
        if version == "latest" {
            return None;
        }
        match compare_versions(without_zeros(&self.short), without_zeros(version)) {
            Ordering::Greater => Some(true),
            Ordering::Equal => self.build_reaches(release_build),
            Ordering::Less => match version.strip_prefix(&format!("{}.", self.short)) {
                None => Some(false),
                Some(_) => self
                    .longer_build()
                    .map(|build| compare_versions(build, version) != Ordering::Less),
            },
        }
    }

    fn longer_build(&self) -> Option<&str> {
        self.build
            .as_deref()
            .filter(|build| build.starts_with(&format!("{}.", self.short)))
    }

    fn build_reaches(&self, release_build: Option<&str>) -> Option<bool> {
        let number = |text: &str| text.parse::<u64>().ok();
        let Some((build, release)) = self
            .build
            .as_deref()
            .and_then(number)
            .zip(release_build.and_then(number))
        else {
            return Some(true);
        };
        let same_scheme = build.max(1).ilog10() == release.max(1).ilog10();
        (build >= release || same_scheme).then_some(build >= release)
    }
}

fn without_zeros(version: &str) -> &str {
    let mut version = version;
    while let Some(shorter) = version.strip_suffix(".0") {
        version = shorter;
    }
    version
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaches(short: &str, build: &str, release: &str) -> Option<bool> {
        let version = BundleVersion {
            short: short.into(),
            build: Some(build.into()),
        };
        version.reaches(release)
    }

    #[test]
    fn a_bundle_is_compared_with_what_the_cask_offers() {
        assert_eq!(reaches("16.3.0", "16.3.0", "17.0.0"), Some(false));
        assert_eq!(reaches("26.8.2", "", "26.08.2"), Some(true));
        assert_eq!(reaches("1.107.0", "101.107.0", "1.106.7"), Some(true));
        assert_eq!(reaches("1.0", "1", "latest"), None);
    }

    #[test]
    fn a_shortened_version_is_settled_by_the_build_or_left_open() {
        assert_eq!(reaches("135.0", "135.0.1", "135.0.1"), Some(true));
        assert_eq!(reaches("135.0", "135.0.1", "135.0.2"), Some(false));
        assert_eq!(reaches("135.0", "7781", "135.0.1"), None);
        assert_eq!(reaches("135.0", "7781", "135.0.0"), Some(true));
    }

    #[test]
    fn the_part_after_a_comma_counts_only_when_it_is_the_same_kind_of_build() {
        assert_eq!(reaches("4.2", "3400", "4.2,3500"), Some(false));
        assert_eq!(reaches("4.2", "3500", "4.2,3500"), Some(true));
        assert_eq!(reaches("4.2", "9999", "4.2,10000"), None);
        assert_eq!(reaches("4.2.0", "3400", "4.2,3500"), Some(false));
        assert_eq!(reaches("4.2", "3500", "4.2,9f8e7d"), Some(true));
    }
}
