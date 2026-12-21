use std::path::Path;

use anyhow::{Context, Result};

use crate::attribution::attribute;
use crate::history::History;
use crate::interval::between;
use crate::snapshot::Snapshot;
use crate::state::{self, State};

const CLOCK_JUMP_SECONDS: i64 = 24 * 3600;

pub fn collect(directory: &Path) -> Result<()> {
    let history = History::at(directory);
    let Some(_lock) = history.lock()? else {
        eprintln!("usage-collector: another run holds the lock, so this one stops");
        return Ok(());
    };
    let previous = state::load(&history.state_path());
    let mut now = read_snapshot(previous.as_ref().map(|state| &state.snapshot))
        .context("cannot read the usage counters")?;
    let previous = previous.filter(|state| continues(&state.snapshot, &now));
    attribute(&mut now, previous.as_ref().map(|state| &state.snapshot));

    let wall = now.wall_seconds;
    let clock_jumped = previous.as_ref().is_some_and(|state| jumped(state, &now));
    let mut next = State {
        snapshot: now,
        combined_hour: previous.as_ref().and_then(|state| state.combined_hour),
        clock_jumped,
    };
    state::save(&history.state_path(), &next)?;

    if let Some(previous) = previous {
        history.add_minute(&between(&previous.snapshot, &next.snapshot)?)?;
    }
    let hour = wall.div_euclid(3600);
    if next.combined_hour != Some(hour) {
        history.combine_hours_before(wall)?;
        if !clock_jumped {
            history.delete_expired(wall)?;
        }
        next.combined_hour = Some(hour);
        state::save(&history.state_path(), &next)?;
    }
    history.clear_failure()
}

fn continues(earlier: &Snapshot, now: &Snapshot) -> bool {
    earlier.boot == now.boot
        && earlier.awake_ns < now.awake_ns
        && earlier.elapsed_ns < now.elapsed_ns
}

fn jumped(state: &State, now: &Snapshot) -> bool {
    let earlier = &state.snapshot;
    let elapsed = ((now.elapsed_ns - earlier.elapsed_ns) / 1_000_000_000) as i64;
    let drift = now.wall_seconds - earlier.wall_seconds - elapsed;
    if drift.abs() < CLOCK_JUMP_SECONDS {
        state.clock_jumped
    } else {
        drift > 0
    }
}

#[cfg(target_os = "macos")]
fn read_snapshot(known: Option<&Snapshot>) -> Result<Snapshot> {
    crate::macos::snapshot(known)
}

#[cfg(not(target_os = "macos"))]
fn read_snapshot(_known: Option<&Snapshot>) -> Result<Snapshot> {
    anyhow::bail!("usage collection does not support this operating system yet")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(wall_seconds: i64, elapsed: u64) -> Snapshot {
        Snapshot {
            wall_seconds,
            elapsed_ns: elapsed * 1_000_000_000,
            ..Snapshot::default()
        }
    }

    #[test]
    fn a_clock_far_ahead_stops_retention_until_it_returns() {
        const YEAR: i64 = 365 * 24 * 3600;
        let state = |snapshot, clock_jumped| State {
            snapshot,
            clock_jumped,
            ..State::default()
        };
        assert!(!jumped(&state(at(1000, 10), false), &at(1060, 70)));
        assert!(jumped(&state(at(1000, 10), false), &at(1060 + YEAR, 70)));
        assert!(jumped(
            &state(at(1000 + YEAR, 10), true),
            &at(1060 + YEAR, 70)
        ));
        assert!(!jumped(&state(at(1000 + YEAR, 10), true), &at(1060, 70)));
    }
}
