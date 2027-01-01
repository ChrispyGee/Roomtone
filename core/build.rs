//! Gives test builds a build identifier to show next to the version number.
//!
//! A released build (made with `ROOMTONE_RELEASE=1`, as the release workflows do) shows just
//! `0.9.7`. Any other build (a developer's, a CI run, a pull request) shows `0.9.7+abc1234`,
//! or `0.9.7+abc1234.dirty` when it was built from uncommitted changes, so a test build can
//! never be mistaken for a release. `ROOMTONE_BUILD_ID` overrides the identifier.
//!
//! The identifier also carries a date and time you can read, in UTC: `0.9.9+2027-01-01.1345.abc1234`
//! means the commit was made at 13:45 UTC on 1 January 2027. A dirty build (uncommitted changes)
//! uses the time the core was built instead, since its code is newer than any commit.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `2027-01-01.1345` (UTC) for a time given as seconds since 1970.
fn stamp(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970-01-01 to a calendar date (Howard Hinnant's civil-from-days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}.{:02}{:02}", rem / 3_600, rem % 3_600 / 60)
}

fn main() {
    println!("cargo:rerun-if-env-changed=ROOMTONE_RELEASE");
    println!("cargo:rerun-if-env-changed=ROOMTONE_BUILD_ID");
    if let Some(dir) = git(&["rev-parse", "--git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
    }
    let release = std::env::var("ROOMTONE_RELEASE").map(|v| v == "1").unwrap_or(false);
    let id = if release {
        String::new()
    } else if let Some(id) = std::env::var("ROOMTONE_BUILD_ID").ok().filter(|v| !v.is_empty()) {
        id
    } else {
        let sha = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
        let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.is_empty()).unwrap_or(false);
        if dirty {
            // Newer than any commit: say when it was built, and build again when the code changes.
            println!("cargo:rerun-if-changed=src");
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            format!("{}.{sha}.dirty", stamp(now))
        } else {
            match git(&["show", "-s", "--format=%ct", "HEAD"]).and_then(|t| t.parse::<i64>().ok()) {
                Some(t) => format!("{}.{sha}", stamp(t)),
                None => sha,
            }
        }
    };
    println!("cargo:rustc-env=ROOMTONE_BUILD_ID={id}");
}
