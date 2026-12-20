use std::time::Duration;

use anyhow::{Context, Result, bail};
use time::{Date, Month};

use super::deadline;

const LOOKBACK_DAYS: usize = 4;
const LOOKUP_LIMIT: Duration = Duration::from_secs(90);
const DATABASES: [&str; 2] = ["core", "extra"];

pub fn newest_published() -> Result<String> {
    let today = deadline::output("date", &["+%F"], LOOKUP_LIMIT)?;
    for date in recent_dates(today.trim(), LOOKBACK_DAYS)? {
        if is_published(&date)? {
            return Ok(date);
        }
    }
    bail!("no Arch Linux Archive snapshot answered in the last {LOOKBACK_DAYS} days")
}

pub fn newer_of(pinned: &str, published: String) -> String {
    if published.as_str() > pinned {
        published
    } else {
        pinned.to_string()
    }
}

fn is_published(date: &str) -> Result<bool> {
    let path = date.replace('-', "/");
    for database in DATABASES {
        let url = format!(
            "https://archive.archlinux.org/repos/{path}/{database}/os/x86_64/{database}.db"
        );
        match deadline::head_status(&url)? {
            200 => {}
            404 => return Ok(false),
            other => bail!("{url} answered {other}"),
        }
    }
    Ok(true)
}

fn recent_dates(today: &str, days: usize) -> Result<Vec<String>> {
    let mut parts = today.split('-').map(str::parse::<u32>);
    let (Some(Ok(year)), Some(Ok(month)), Some(Ok(day))) =
        (parts.next(), parts.next(), parts.next())
    else {
        bail!("{today} is not a date");
    };
    let month = Month::try_from(u8::try_from(month)?)?;
    let mut date = Date::from_calendar_date(i32::try_from(year)?, month, u8::try_from(day)?)
        .with_context(|| format!("{today} is not a date"))?;
    let mut dates = Vec::new();
    for _ in 0..=days {
        dates.push(format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            u8::from(date.month()),
            date.day()
        ));
        date = date.previous_day().context("date out of range")?;
    }
    Ok(dates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_dates_count_back_across_a_month_end() {
        assert_eq!(
            recent_dates("2027-03-02", 3).unwrap(),
            ["2027-03-02", "2027-03-01", "2027-02-28", "2027-02-27"]
        );
    }

    #[test]
    fn a_pin_never_moves_backwards() {
        assert_eq!(newer_of("2026-12-19", "2026-12-18".into()), "2026-12-19");
        assert_eq!(newer_of("2026-12-19", "2026-12-20".into()), "2026-12-20");
    }
}
