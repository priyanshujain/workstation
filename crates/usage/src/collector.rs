use std::path::Path;

use anyhow::{Context, Result};

use crate::attribution::attribute;
use crate::history::History;
use crate::interval::between;
use crate::row::Sample;
use crate::snapshot::Snapshot;
use crate::state::{self, State};

const DAY_SECONDS: i64 = 24 * 3600;
const CLOCK_TRUSTED_AFTER_NS: u64 = 7 * 24 * 3600 * 1_000_000_000;

pub fn collect(directory: &Path) -> Result<()> {
    let history = History::at(directory);
    let _lock = history.lock()?;
    let stored = state::load(&history.state_path());
    let mut now = read_snapshot(stored.as_ref().map(|state| &state.snapshot))
        .context("cannot read the usage counters")?;

    let wall = now.wall_seconds;
    let clock_doubted_for_ns = match &stored {
        Some(state) => clock_doubt(state, &now),
        None => {
            let newest = history.latest()?.map(|sample| sample.machine.end);
            newest.filter(|end| wall - end >= DAY_SECONDS).map(|_| 0)
        }
    };
    let previous = stored.filter(|state| continues(&state.snapshot, &now));
    attribute(&mut now, previous.as_ref().map(|state| &state.snapshot));

    let mut next = State {
        snapshot: now,
        combined_hour: previous.as_ref().and_then(|state| state.combined_hour),
        clock_doubted_for_ns,
    };
    state::save(&history.state_path(), &next)?;

    if let Some(previous) = previous {
        let mut sample = between(&previous.snapshot, &next.snapshot)?;
        sample.machine.idle &= !works_unattended(&sample);
        history.add_minute(&sample)?;
    }
    let hour = wall.div_euclid(3600);
    if next.combined_hour != Some(hour) {
        history.combine_hours_before(wall)?;
        if clock_doubted_for_ns.is_none() {
            history.delete_expired(wall)?;
        }
        next.combined_hour = Some(hour);
        state::save(&history.state_path(), &next)?;
    }
    history.record_collection(&next.snapshot)?;
    history.clear_failure()
}

fn continues(earlier: &Snapshot, now: &Snapshot) -> bool {
    earlier.boot == now.boot
        && earlier.awake_ns < now.awake_ns
        && earlier.elapsed_ns < now.elapsed_ns
}

fn clock_doubt(state: &State, now: &Snapshot) -> Option<u64> {
    let earlier = &state.snapshot;
    let counted_ns = if earlier.boot == now.boot {
        now.elapsed_ns.saturating_sub(earlier.elapsed_ns)
    } else {
        now.elapsed_ns
    };
    let unexplained = now.wall_seconds - earlier.wall_seconds - (counted_ns / 1_000_000_000) as i64;
    if unexplained >= DAY_SECONDS {
        return Some(0);
    }
    if unexplained <= -DAY_SECONDS {
        return None;
    }
    state
        .clock_doubted_for_ns
        .map(|doubted| doubted + counted_ns)
        .filter(|doubted| *doubted < CLOCK_TRUSTED_AFTER_NS)
}

#[cfg(target_os = "macos")]
fn read_snapshot(known: Option<&Snapshot>) -> Result<Snapshot> {
    crate::macos::snapshot(known)
}

#[cfg(target_os = "linux")]
fn read_snapshot(known: Option<&Snapshot>) -> Result<Snapshot> {
    crate::linux::snapshot(known)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn read_snapshot(_known: Option<&Snapshot>) -> Result<Snapshot> {
    anyhow::bail!("usage collection does not support this operating system yet")
}

#[cfg(target_os = "linux")]
fn works_unattended(sample: &Sample) -> bool {
    crate::linux::works_unattended(sample)
}

#[cfg(not(target_os = "linux"))]
fn works_unattended(_sample: &Sample) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const YEAR: i64 = 365 * DAY_SECONDS;

    fn at(boot: &str, wall_seconds: i64, elapsed: u64) -> Snapshot {
        Snapshot {
            boot: boot.into(),
            wall_seconds,
            elapsed_ns: elapsed * 1_000_000_000,
            ..Snapshot::default()
        }
    }

    fn doubt(earlier: Snapshot, doubted: Option<u64>, now: Snapshot) -> Option<u64> {
        let state = State {
            snapshot: earlier,
            clock_doubted_for_ns: doubted,
            ..State::default()
        };
        clock_doubt(&state, &now)
    }

    #[test]
    fn a_clock_far_ahead_is_doubted_until_it_returns_or_lasts_a_week() {
        let before = || at("a", 1000, 10);
        let ahead = || at("a", 1060 + YEAR, 70);
        assert_eq!(doubt(before(), None, at("a", 1060, 70)), None);
        assert_eq!(doubt(before(), None, ahead()), Some(0));
        assert_eq!(doubt(ahead(), Some(0), at("a", 1120, 130)), None);
        let week = CLOCK_TRUSTED_AFTER_NS / 1_000_000_000;
        let later = at("a", 1060 + YEAR + week as i64, 70 + week);
        assert_eq!(doubt(ahead(), Some(0), later), None);
    }

    #[test]
    fn a_boot_neither_hides_a_clock_far_ahead_nor_forgets_the_doubt() {
        let before = || at("a", 1000, 900);
        assert!(doubt(before(), None, at("b", 1000 + YEAR, 20)).is_some());
        assert!(doubt(before(), Some(5), at("b", 1300, 20)).is_some());
        assert_eq!(doubt(before(), None, at("b", 1300, 20)), None);
    }
}
