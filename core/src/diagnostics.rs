//! Where the app writes down what went wrong.
//!
//! Release builds set `windows_subsystem = "windows"`, so the process owns no
//! console and `eprintln!` has nowhere to go. It does not *fail* - a detached
//! stderr reports success and discards the line - which is worse than failing:
//! every diagnostic the app emits is silently thrown away, and a panic leaves
//! nothing at all behind. Everything here appends to
//! `%APPDATA%\mullion\mullion.log` instead, next to `config.toml`.
//!
//! Nothing in this module panics or returns an error. Logging is what runs
//! *while* something is already going wrong, so it must never be able to
//! become the second failure.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Past this, the log rolls over to `mullion.log.old`. The app is meant to
/// sit in the tray for weeks at a time, so an unbounded file is a real risk
/// on someone else's disk; two bounded files keep recent history without it.
const MAX_LOG_BYTES: u64 = 256 * 1024;

/// `%APPDATA%\mullion\mullion.log`, alongside the config file - so the
/// fallback path used off-Windows for tests applies here too.
pub fn log_path() -> PathBuf {
    crate::settings::config_path().with_file_name("mullion.log")
}

/// Appends one timestamped line, best-effort.
pub fn log(message: &str) {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    rotate_if_oversized(&path);

    let line = format!("{} {message}\n", format_utc(now_secs()));
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Records every panic - on any thread - before handing off to the default
/// hook. Module workers run on their own threads, where a panic would
/// otherwise just quietly kill that thread and leave the UI showing stale
/// data with no explanation.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(&format!("PANIC {}", describe_panic(info)));
        previous(info);
    }));
}

fn describe_panic(info: &std::panic::PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("<unnamed>").to_string();
    let payload = panic_message(info.payload());
    match info.location() {
        Some(at) => format!(
            "in thread '{name}' at {}:{}:{}: {payload}",
            at.file(),
            at.line(),
            at.column()
        ),
        None => format!("in thread '{name}': {payload}"),
    }
}

/// `panic!` payloads are `&'static str` for a literal message and `String`
/// once anything is formatted into them; anything else is a `panic_any` the
/// app never uses.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "<non-string panic payload>".to_string()
}

fn rotate_if_oversized(path: &Path) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    if metadata.len() <= MAX_LOG_BYTES {
        return;
    }
    // Replaces any previous `.old`, so this is two files forever.
    let _ = std::fs::rename(path, path.with_extension("log.old"));
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

/// Epoch seconds to `YYYY-MM-DD HH:MM:SSZ`, in UTC.
///
/// Hand-rolled rather than taking on a date crate: this is the only place in
/// the app that needs a calendar at all, and UTC sidesteps the question of
/// what a log timestamp means across a DST boundary.
pub fn format_utc(secs: u64) -> String {
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let time_of_day = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to (year,
/// month, day), correct for the full proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Shift the epoch to 0000-03-01, which puts the leap day at the end of
    // the year and makes the month arithmetic below branch-free.
    let shifted = days + 719_468;
    let era = if shifted >= 0 { shifted } else { shifted - 146_096 } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    let year = year_of_era as i64 + era * 400;
    (year + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_epoch_itself() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00Z");
    }

    #[test]
    fn formats_a_known_instant() {
        // 1700000000 is 2023-11-14T22:13:20Z.
        assert_eq!(format_utc(1_700_000_000), "2023-11-14 22:13:20Z");
    }

    #[test]
    fn handles_a_leap_day() {
        // 2024-02-29T12:00:00Z - the case a naive 365-day calculation gets
        // wrong, and the reason this uses a real calendar conversion.
        assert_eq!(format_utc(1_709_208_000), "2024-02-29 12:00:00Z");
    }

    #[test]
    fn handles_the_end_of_a_century_non_leap_year() {
        // 1900 was not a leap year; 2000 was. 2000-02-29T00:00:00Z.
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00Z");
    }

    #[test]
    fn log_path_sits_beside_the_config_file() {
        let log = log_path();
        assert_eq!(log.file_name().unwrap(), "mullion.log");
        assert_eq!(log.parent(), crate::settings::config_path().parent());
    }

    #[test]
    fn panic_messages_are_extracted_from_both_payload_shapes() {
        let literal: Box<dyn std::any::Any + Send> = Box::new("boom");
        assert_eq!(panic_message(&*literal), "boom");

        let formatted: Box<dyn std::any::Any + Send> = Box::new("boom 42".to_string());
        assert_eq!(panic_message(&*formatted), "boom 42");
    }
}
