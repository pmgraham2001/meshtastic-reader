//! Appends lines to one file per day, named after the local date.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate};

pub struct DailyLog {
    dir: PathBuf,
    current: Option<(NaiveDate, File)>,
}

impl DailyLog {
    pub fn new(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        Ok(Self { dir: dir.to_owned(), current: None })
    }

    /// Appends `line`, which starts with its time of day, after the date.
    pub fn write(&mut self, now: DateTime<Local>, line: &str) -> Result<()> {
        let date = now.date_naive();
        let path = self.dir.join(format!("meshtastic-{date}.log"));
        let file = match &mut self.current {
            Some((day, file)) if *day == date => file,
            current => {
                let file = OpenOptions::new().create(true).append(true).open(&path);
                let file = file.with_context(|| format!("could not open {}", path.display()))?;
                &mut current.insert((date, file)).1
            }
        };
        // A single write, so that anyone following the file sees whole lines.
        file.write_all(format!("{date} {line}\n").as_bytes())
            .with_context(|| format!("could not write to {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn one_file_per_day_and_restarts_append() {
        let dir = std::env::temp_dir().join(format!("meshtastic-log-test-{}", std::process::id()));
        let at = |day, hour| Local.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap();

        let mut log = DailyLog::new(&dir).unwrap();
        log.write(at(27, 23), "23:00:00 a").unwrap();
        log.write(at(28, 0), "00:00:00 b").unwrap();
        // A restart on the same day must not overwrite what is there.
        DailyLog::new(&dir).unwrap().write(at(28, 1), "01:00:00 c").unwrap();

        let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
        let (first, second) = (read("meshtastic-2026-12-27.log"), read("meshtastic-2026-12-28.log"));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(first, "2026-12-27 23:00:00 a\n");
        assert_eq!(second, "2026-12-28 00:00:00 b\n2026-12-28 01:00:00 c\n");
    }
}
