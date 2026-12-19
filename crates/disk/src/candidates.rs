use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Result, bail};

use crate::cleanup::{CleanAction, Measure, Size, Target, measure};
use crate::conventions::{Kind, Places, Recovery};
use crate::liveness::Liveness;
use crate::offers::{DOCKER_BUILD_CACHE_ID, NIX_GARBAGE_ID, ids, offers};
use crate::util::format_size;

pub struct Candidate {
    pub id: String,
    pub comes_back: &'static str,
    pub target: Target,
}

pub fn discover(closed: &[PathBuf]) -> Vec<Candidate> {
    let report = crate::report::load(SystemTime::now());
    let projects = report
        .as_ref()
        .map(|report| report.to_projects())
        .unwrap_or_default();
    let targets = Places::current()
        .map(|places| offers(&places, closed, &projects))
        .unwrap_or_default();
    ids(&targets)
        .into_iter()
        .zip(targets)
        .map(|(id, target)| {
            let known = report.as_ref().and_then(|report| match id.as_str() {
                NIX_GARBAGE_ID => report.nix_garbage,
                DOCKER_BUILD_CACHE_ID => report.docker_build_cache,
                _ => None,
            });
            Candidate {
                comes_back: recovery_of(&target.name).label(),
                target: target.of_size(known),
                id,
            }
        })
        .collect()
}

pub fn recovery_of(name: &str) -> Recovery {
    let kind = name.split(" > ").next().unwrap_or(name);
    Kind::from_label(kind).map_or(Recovery::Unknown, Kind::recovery)
}

pub fn measured(candidates: Vec<Candidate>, closed: &[PathBuf]) -> Vec<Candidate> {
    let (labels, mut targets): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .map(|candidate| ((candidate.id, candidate.comes_back), candidate.target))
        .unzip();
    measure(&mut targets, closed);
    labels
        .into_iter()
        .zip(targets)
        .map(|((id, comes_back), target)| Candidate {
            id,
            comes_back,
            target,
        })
        .collect()
}

pub fn choose(
    candidates: Vec<Candidate>,
    names: &[String],
    closed: &[PathBuf],
) -> Result<Vec<Candidate>> {
    let roots = roots(&candidates);
    let mut picked: Vec<usize> = Vec::new();
    let mut inside: Vec<Candidate> = Vec::new();
    for name in names {
        match candidate_index(&candidates, &roots, name)? {
            Some(index) if !picked.contains(&index) => picked.push(index),
            Some(_) => {}
            None => inside.push(path_inside(&candidates, &roots, name, closed)?),
        }
    }
    let mut chosen: Vec<Candidate> = candidates
        .into_iter()
        .enumerate()
        .filter(|(index, _)| picked.contains(index))
        .map(|(_, candidate)| candidate)
        .collect();
    for candidate in inside {
        if !covered(&candidate, &chosen) {
            chosen.push(candidate);
        }
    }
    Ok(chosen)
}

pub fn refusal(target: &Target, live: &Liveness) -> Option<String> {
    if target.size().denials().unattended > 0 {
        return Some("left closed, needs Full Disk Access".to_string());
    }
    let reason = target.refuse_if_in_use(live).err()?;
    let prefix = format!("{}: ", target.name);
    Some(reason.strip_prefix(&prefix).unwrap_or(&reason).to_string())
}

fn check_given(name: &str) -> Result<()> {
    let given = Path::new(name);
    if !given.exists() && !given.is_symlink() {
        return Ok(());
    }
    if !given.is_absolute() {
        bail!("{name}: paths must be absolute");
    }
    if given.components().any(|c| c == Component::ParentDir) {
        bail!("{name}: give the path without ..");
    }
    if given.is_symlink() {
        bail!("{name}: is a symlink, name what it points to");
    }
    Ok(())
}

pub fn roots(candidates: &[Candidate]) -> Vec<Option<PathBuf>> {
    candidates
        .iter()
        .map(|candidate| canonical(&candidate.target))
        .collect()
}

pub fn total_label(sizes: &[Size]) -> String {
    let bytes: u64 = sizes.iter().map(|size| size.bytes()).sum();
    let complete = sizes.iter().all(|size| size.total().is_some());
    match (complete, bytes) {
        (true, _) => format_size(bytes),
        (false, 0) => "size unknown".to_string(),
        (false, _) => format!("at least {}", format_size(bytes)),
    }
}

fn candidate_index(
    candidates: &[Candidate],
    roots: &[Option<PathBuf>],
    name: &str,
) -> Result<Option<usize>> {
    if let Some(index) = candidates.iter().position(|candidate| candidate.id == name) {
        return Ok(Some(index));
    }
    check_given(name)?;
    let Ok(path) = Path::new(name).canonicalize() else {
        return Ok(None);
    };
    Ok(roots.iter().position(|root| root.as_ref() == Some(&path)))
}

fn canonical(target: &Target) -> Option<PathBuf> {
    target.path()?.canonicalize().ok()
}

fn drillable(target: &Target) -> bool {
    matches!(
        target.action(),
        CleanAction::RemoveContents(_) | CleanAction::RemoveDir(_)
    )
}

fn path_inside(
    candidates: &[Candidate],
    roots: &[Option<PathBuf>],
    name: &str,
    closed: &[PathBuf],
) -> Result<Candidate> {
    let given = Path::new(name);
    if !given.is_absolute() {
        bail!("{name}: no candidate has this id, run `wsctl disk clean` to list them");
    }
    let Ok(path) = given.canonicalize() else {
        bail!("{name}: does not exist");
    };
    let Some(owner) = candidates.iter().zip(roots).find_map(|(candidate, root)| {
        let root = root.as_ref()?;
        (drillable(&candidate.target) && path.starts_with(root)).then_some(candidate)
    }) else {
        bail!("{name}: Workstation has no rule to clean this");
    };
    if crate::sweep::is_closed(&path, closed) {
        bail!("{name}: left closed, needs Full Disk Access");
    }
    let label = path.display().to_string();
    let target = if path.is_dir() {
        Target::pending(
            &label,
            "",
            Measure::Tree(path.clone()),
            CleanAction::RemoveDir(path),
        )
    } else {
        let size = path.metadata().map(|m| m.len()).unwrap_or(0);
        Target::new(&label, "", size, CleanAction::RemoveFile(path))
    };
    let target = match owner.target.owner_app() {
        Some(app) => target.owned_by_app(app),
        None => target,
    };
    Ok(Candidate {
        id: label,
        comes_back: owner.comes_back,
        target,
    })
}

fn covered(candidate: &Candidate, chosen: &[Candidate]) -> bool {
    let Some(path) = candidate.target.path() else {
        return false;
    };
    chosen.iter().any(|other| {
        canonical(&other.target).is_some_and(|root| {
            path.starts_with(&root) && (drillable(&other.target) || path == root)
        })
    })
}

pub fn inspect<T>(
    candidates: &[Candidate],
    roots: &[Option<PathBuf>],
    name: &str,
    closed: &[PathBuf],
    check: impl FnOnce(&Target) -> T,
) -> Result<T> {
    match candidate_index(candidates, roots, name)? {
        Some(index) => Ok(check(&candidates[index].target)),
        None => Ok(check(&path_inside(candidates, roots, name, closed)?.target)),
    }
}
