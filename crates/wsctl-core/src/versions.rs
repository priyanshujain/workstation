use std::cmp::Ordering;

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (a_release, a_pre) = split_prerelease(a);
    let (b_release, b_pre) = split_prerelease(b);
    compare_parts(a_release, b_release).then_with(|| match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => compare_parts(a, b),
    })
}

fn split_prerelease(version: &str) -> (&str, Option<&str>) {
    match version.split_once('-') {
        Some((release, pre)) => (release, Some(pre)),
        None => (version, None),
    }
}

fn compare_parts(a: &str, b: &str) -> Ordering {
    let parts = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    for (x, y) in a.iter().zip(&b) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert_eq!(compare_versions("1.100.0", "1.99.1"), Ordering::Greater);
        assert_eq!(compare_versions("26.08.2", "26.8.2"), Ordering::Equal);
        assert_eq!(compare_versions("3.13", "3.13.1"), Ordering::Less);
        assert_eq!(compare_versions("1.2.0-rc1", "1.2.0"), Ordering::Less);
        assert_eq!(compare_versions("1.2.0-rc1", "1.1.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.22.0-0", "1.22.0"), Ordering::Less);
        assert_eq!(compare_versions("1.22.0-0", "1.21.13"), Ordering::Greater);
    }
}
