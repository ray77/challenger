//! Parser for `ls -la` (long format, LC_ALL=C) – used in SCP mode, where the
//! server offers no SFTP and listings come from the shell.

use super::backend::RemoteEntry;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use std::time::SystemTime;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Entries of an `ls -la` output ("total", "." and ".." are skipped).
/// `now` decides the year of dates shown with a time instead of a year.
pub fn parse(text: &str, now: chrono::DateTime<Local>) -> Vec<RemoteEntry> {
    text.lines().filter_map(|l| parse_line(l, now)).filter(|e| e.name != "." && e.name != "..").collect()
}

/// Whitespace-separated fields with their start position in the line.
fn fields(line: &str) -> Vec<(usize, &str)> {
    let mut out = vec![];
    let mut start = None;
    for (i, c) in line.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push((s, &line[s..i]));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, &line[s..]));
    }
    out
}

pub fn parse_line(line: &str, now: chrono::DateTime<Local>) -> Option<RemoteEntry> {
    let f = fields(line);
    let perms = f.first()?.1;
    let kind = perms.chars().next()?;
    if perms.len() < 10 || !"-dlcbps".contains(kind) {
        return None;
    }
    // perms links owner group size month day time|year name
    // Devices show "major, minor" instead of the size: one field more.
    let mut i = 4;
    let size = if f.get(i)?.1.ends_with(',') {
        i += 1;
        0
    } else {
        f.get(i)?.1.parse::<u64>().ok()?
    };
    let mon = f.get(i + 1)?.1;
    let month = MONTHS.iter().position(|m| *m == mon)? as u32 + 1;
    let day: u32 = f.get(i + 2)?.1.parse().ok()?;
    let ty = f.get(i + 3)?;
    let name_start = ty.0 + ty.1.len() + 1;
    let mut name = line.get(name_start..)?.to_string();
    if name.is_empty() {
        return None;
    }
    let is_link = kind == 'l';
    if is_link {
        if let Some(p) = name.find(" -> ") {
            name.truncate(p);
        }
    }
    let modified = date(month, day, ty.1, now);
    Some(RemoteEntry { name, is_dir: kind == 'd', is_link, size, modified })
}

/// "Dec 12 16:28" (this year, or last year if that would be in the future) or "Dec 12 2024".
fn date(month: u32, day: u32, time_or_year: &str, now: chrono::DateTime<Local>) -> Option<SystemTime> {
    let (year, h, m) = match time_or_year.split_once(':') {
        Some((h, m)) => {
            let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
            let mut y = now.year();
            let d = NaiveDate::from_ymd_opt(y, month, day)?;
            if d > now.date_naive() + chrono::Days::new(1) {
                y -= 1;
            }
            (y, h, m)
        }
        None => (time_or_year.parse::<i32>().ok()?, 0, 0),
    };
    let dt = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(h, m, 0)?;
    let local = Local.from_local_datetime(&dt).earliest()?;
    Some(local.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> chrono::DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 12, 17, 0, 0).unwrap()
    }

    #[test]
    fn gnu_and_bsd_listings() {
        let text = "total 32\n\
drwxr-xr-x  5 anna staff  160 Dec 12 16:28 .\n\
drwxr-xr-x 20 root wheel  640 Jan  3  2025 ..\n\
-rw-r--r--@ 1 anna staff 1234 Dec  2 22:09 Mein Bericht  v2.txt\n\
drwxr-xr-x+ 3 anna staff   96 Nov 30 08:00 Bilder\n\
lrwxrwxrwx  1 anna anna    11 Jan  1  2025 neu -> ../ziel dir\n\
crw-rw-rw-  1 root wheel  3,   2 Dec 12 16:00 null\n\
-rw-r--r--  1 anna staff    0 Dec 31 23:59 silvester\n";
        let e = parse(text, now());
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Mein Bericht  v2.txt", "Bilder", "neu", "null", "silvester"]);
        assert_eq!(e[0].size, 1234);
        assert!(!e[0].is_dir && e[1].is_dir);
        assert!(e[2].is_link && !e[2].is_dir);
        assert_eq!(e[3].size, 0);
        let year = |x: &RemoteEntry| chrono::DateTime::<Local>::from(x.modified.unwrap()).year();
        assert_eq!(year(&e[0]), 2026);
        assert_eq!(year(&e[2]), 2025);
        // "Dec 31 23:59" would be in the future: last year.
        assert_eq!(year(&e[4]), 2025);
    }

    /// BusyBox (Alpine, e.g. Home Assistant add-ons): wide columns, no "@"/"+".
    #[test]
    fn busybox_listing() {
        let text = "total 12\n\
drwxr-xr-x    6 root     root          4096 Dec 12 16:40 .\n\
drwxr-xr-x    1 root     root          4096 Oct  4  2025 ..\n\
-rw-r--r--    1 root     root         21483 Dec 12 16:39 configuration.yaml\n\
drwxr-xr-x    2 root     root          4096 Nov 30 08:00 custom_components\n\
lrwxrwxrwx    1 root     root            14 Dec  1 10:00 secrets -> /data/secrets\n";
        let e = parse(text, now());
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["configuration.yaml", "custom_components", "secrets"]);
        assert_eq!(e[0].size, 21483);
        assert!(e[1].is_dir && e[2].is_link);
    }

    #[test]
    fn ignores_garbage() {
        assert!(parse_line("ls: cannot access 'x': No such file", now()).is_none());
        assert!(parse_line("", now()).is_none());
        assert!(parse_line("total 0", now()).is_none());
    }
}
