use std::collections::HashMap;
use std::path::Path;

use crate::audit::Audit;
use crate::conventions::{Kind, Recovery};
use crate::overview::{DiskOverview, Volume};
use crate::report::{self, Report};
use crate::util::format_size;

const OWNERS_SHOWN: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub size: u64,
    pub owners: Vec<(String, u64)>,
    pub recovery: Recovery,
    pub notes: Vec<String>,
}

fn recovery_of(name: &str) -> Recovery {
    Kind::from_label(name).map_or(Recovery::Unknown, Kind::recovery)
}

pub fn of_report(
    report: &Report,
    overview: Option<&DiskOverview>,
    volumes: &[Volume],
    home: Option<&Path>,
) -> Vec<Line> {
    let mut audit = report.to_audit();
    for path in audit.categories.iter_mut().flat_map(|c| &mut c.paths) {
        path.size = report.size_without_garbage(&path.path, path.size);
    }
    let mut lines = lines(&audit, overview, home);
    split_volumes(&mut lines, volumes);
    split_nix_garbage(&mut lines, report.nix_garbage);
    split_docker_build_cache(&mut lines, report.docker_build_cache);
    if let Some(at) = report.root_only_at
        && at != report.generated_at
    {
        let carried = report.root_only.iter().map(|(_, size)| size).sum();
        split_root_only(&mut lines, carried, &report::age_of(at));
    }
    lines
}

pub fn lines(audit: &Audit, overview: Option<&DiskOverview>, home: Option<&Path>) -> Vec<Line> {
    let mut lines: Vec<Line> = audit
        .categories
        .iter()
        .map(|category| {
            let mut owners: HashMap<&str, u64> = HashMap::new();
            for path in &category.paths {
                *owners.entry(path.label.as_str()).or_default() += path.size;
            }
            Line {
                recovery: recovery_of(&category.name),
                name: category.name.clone(),
                size: category.total_size,
                owners: biggest(owners.into_iter().map(|(o, s)| (o.to_string(), s))),
                notes: Vec::new(),
            }
        })
        .collect();

    if audit.unattributed() > 0 {
        lines.push(Line {
            name: "Other".into(),
            recovery: Recovery::Unknown,
            notes: Vec::new(),
            size: audit.unattributed(),
            owners: biggest(
                audit
                    .largest_unattributed(OWNERS_SHOWN)
                    .into_iter()
                    .map(|(path, size)| (short(path, home), size)),
            ),
        });
    }
    lines.retain(|line| line.size > 0);
    lines.sort_by_key(|line| std::cmp::Reverse(line.size));

    if let Some(overview) = overview {
        let unreached = overview.data_used.saturating_sub(audit.measured());
        if unreached > 0 {
            let refused = refused_roots(audit);
            let in_home = refused
                .iter()
                .any(|(name, _)| USER_ROOTS.contains(&name.as_str()));
            lines.push(Line {
                name: "Not reached".into(),
                recovery: if in_home || refused.is_empty() {
                    Recovery::Unknown
                } else {
                    Recovery::System
                },
                size: unreached,
                owners: Vec::new(),
                notes: refused
                    .into_iter()
                    .map(|(name, count)| format!("{name}: {count} folders could not be opened"))
                    .collect(),
            });
        }
        if overview.other_volumes > 0 {
            lines.push(Line {
                name: if cfg!(target_os = "macos") {
                    "Other volumes".into()
                } else {
                    "Reserved".into()
                },
                size: overview.other_volumes,
                recovery: Recovery::System,
                notes: Vec::new(),
                owners: Vec::new(),
            });
        }
    }
    lines
}

const OTHER_VOLUMES: [&str; 2] = ["Other volumes", "Reserved"];
const VOLUME_DRIFT: u64 = 100_000_000;

pub fn split_volumes(lines: &mut Vec<Line>, volumes: &[Volume]) {
    let Some(index) = lines
        .iter()
        .position(|l| OTHER_VOLUMES.contains(&l.name.as_str()))
    else {
        return;
    };
    if volumes.is_empty() {
        return;
    }
    let whole = lines.remove(index).size;
    let mut named: Vec<Line> = volumes
        .iter()
        .filter(|v| v.used > 0)
        .map(|v| Line {
            name: if v.nix_store {
                Kind::Nix.label().to_string()
            } else {
                format!("{} volume", v.name)
            },
            size: v.used,
            owners: Vec::new(),
            notes: Vec::new(),
            recovery: if v.nix_store {
                Recovery::Refetch
            } else {
                Recovery::System
            },
        })
        .collect();
    named.sort_by_key(|l| std::cmp::Reverse(l.size));
    let rest = whole.saturating_sub(named.iter().map(|l| l.size).sum());
    if rest > VOLUME_DRIFT {
        named.push(Line {
            name: "Other volumes".into(),
            size: rest,
            owners: Vec::new(),
            recovery: Recovery::System,
            notes: Vec::new(),
        });
    }
    lines.splice(index..index, named);
}

pub const NIX_GARBAGE: &str = "Nix garbage";
pub const DOCKER_BUILD_CACHE: &str = "Docker build cache";

pub fn split_nix_garbage(lines: &mut Vec<Line>, garbage: Option<u64>) {
    split_reclaimable(
        lines,
        garbage,
        Kind::Nix,
        NIX_GARBAGE,
        "store paths no generation or GC root uses",
    );
}

fn split_docker_build_cache(lines: &mut Vec<Line>, cache: Option<u64>) {
    split_reclaimable(
        lines,
        cache,
        Kind::AppData,
        DOCKER_BUILD_CACHE,
        "image build steps Docker keeps to build faster; images, containers and volumes stay",
    );
}

fn split_reclaimable(
    lines: &mut Vec<Line>,
    bytes: Option<u64>,
    part_of: Kind,
    name: &str,
    note: &str,
) {
    let Some(bytes) = bytes.filter(|bytes| *bytes > 0) else {
        return;
    };
    let Some(index) = lines.iter().position(|l| l.name == part_of.label()) else {
        return;
    };
    let bytes = bytes.min(lines[index].size);
    lines[index].size -= bytes;
    lines.insert(
        index + 1,
        Line {
            name: name.into(),
            size: bytes,
            owners: Vec::new(),
            recovery: Recovery::Safe,
            notes: vec![note.into()],
        },
    );
}

pub fn split_root_only(lines: &mut Vec<Line>, carried: u64, age: &str) {
    let Some(index) = lines.iter().position(|l| l.name == "Not reached") else {
        return;
    };
    let carried = carried.min(lines[index].size);
    if carried == 0 {
        return;
    }
    lines[index].size -= carried;
    lines.insert(
        index,
        Line {
            name: "Root only".into(),
            size: carried,
            owners: Vec::new(),
            recovery: Recovery::System,
            notes: vec![format!("measured as root {age}")],
        },
    );
    if lines[index + 1].size == 0 {
        lines.remove(index + 1);
    }
}

pub fn render(lines: &[Line], overview: Option<&DiskOverview>) -> String {
    let mut out = String::new();
    if let Some(overview) = overview {
        out.push_str(&format!(
            "{} used of {}\n",
            format_size(overview.used()),
            format_size(overview.total)
        ));
    }
    let width = lines.iter().map(|l| l.name.len()).max().unwrap_or(0);
    for line in lines {
        let mut owners: Vec<String> = line
            .owners
            .iter()
            .map(|(owner, size)| format!("{owner} {}", format_size(*size)))
            .collect();
        owners.extend(line.notes.iter().cloned());
        out.push_str(
            format!(
                "{:<width$}  {:>9}  {:<7}  {}",
                line.name,
                format_size(line.size),
                line.recovery.label(),
                owners.join(", ")
            )
            .trim_end(),
        );
        out.push('\n');
    }
    out
}

const USER_ROOTS: [&str; 3] = ["Home", "User Library", "Other users"];

fn refused_roots(audit: &Audit) -> Vec<(String, usize)> {
    let mut refused: Vec<(String, usize)> = audit
        .roots
        .iter()
        .map(|root| (root.name.clone(), root.denials.total()))
        .filter(|(_, count)| *count > 0)
        .collect();
    refused.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    refused
}

fn biggest(owners: impl Iterator<Item = (String, u64)>) -> Vec<(String, u64)> {
    let mut owners: Vec<(String, u64)> = owners.filter(|(_, size)| *size > 0).collect();
    owners.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    owners.truncate(OWNERS_SHOWN);
    owners
}

fn short(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{Category, CategoryPath};
    use crate::sweep::{Denials, RootUsage};
    use std::path::PathBuf;

    const GB: u64 = 1_000_000_000;

    fn audit() -> Audit {
        let path = |label: &str, size: u64| CategoryPath {
            label: label.into(),
            path: PathBuf::from(format!("/x/{label}")),
            size,
            times: Default::default(),
        };
        Audit {
            roots: vec![RootUsage {
                name: "Home".into(),
                path: "/home/u".into(),
                total: 40 * GB,
                children: Vec::new(),
                refused_children: Vec::new(),
                unattributed_total: 10 * GB,
                unattributed: vec![(PathBuf::from("/home/u/media"), 10 * GB)],
                unreadable: Vec::new(),
                denials: Denials::default(),
            }],
            categories: vec![
                Category {
                    name: "Caches".into(),
                    total_size: 20 * GB,
                    paths: vec![
                        path("tool", 12 * GB),
                        path("tool", 3 * GB),
                        path("app", 5 * GB),
                    ],
                },
                Category {
                    name: "Logs".into(),
                    total_size: 10 * GB,
                    paths: vec![path("app", 10 * GB)],
                },
            ],
        }
    }

    fn overview() -> DiskOverview {
        DiskOverview {
            total: 100 * GB,
            free: 40 * GB,
            data_used: 50 * GB,
            other_volumes: 10 * GB,
        }
    }

    #[test]
    fn kinds_come_biggest_first_with_owners_summed_across_their_folders() {
        let lines = lines(&audit(), None, Some(Path::new("/home/u")));

        assert_eq!(lines[0].name, "Caches");
        assert_eq!(
            lines[0].owners,
            vec![("tool".to_string(), 15 * GB), ("app".to_string(), 5 * GB)]
        );
        assert_eq!(lines[1].name, "Logs");
        assert_eq!(lines[2].name, "Other");
        assert_eq!(lines[2].owners, vec![("~/media".to_string(), 10 * GB)]);
    }

    #[test]
    fn what_the_walk_did_not_reach_and_other_volumes_close_the_total() {
        let overview = overview();
        let lines = lines(&audit(), Some(&overview), None);

        let tail: Vec<(&str, u64)> = lines[3..]
            .iter()
            .map(|l| (l.name.as_str(), l.size))
            .collect();
        assert_eq!(
            tail,
            vec![
                ("Not reached", 10 * GB),
                (
                    if cfg!(target_os = "macos") {
                        "Other volumes"
                    } else {
                        "Reserved"
                    },
                    10 * GB
                )
            ]
        );
        let listed: u64 = lines.iter().map(|l| l.size).sum();
        assert_eq!(listed, overview.used());
    }

    #[test]
    fn rendering_is_one_line_per_kind_after_the_headline() {
        let overview = overview();
        let text = render(&lines(&audit(), Some(&overview), None), Some(&overview));
        let rows: Vec<&str> = text.lines().collect();

        assert_eq!(rows.len(), 6);
        assert!(
            rows[0].starts_with(&format!("{} used of", format_size(60 * GB))),
            "{text}"
        );
        assert!(rows[1].starts_with("Caches"), "{text}");
        assert!(
            rows[1].ends_with(&format!(
                "tool {}, app {}",
                format_size(15 * GB),
                format_size(5 * GB)
            )),
            "{text}"
        );
    }
}
