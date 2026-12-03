//! Gives test builds a build identifier to show next to the version number.
//!
//! A released build (made with `ROOMTONE_RELEASE=1`, as the release workflows do) shows just
//! `0.9.7`. Any other build (a developer's, a CI run, a pull request) shows `0.9.7+abc1234`,
//! or `0.9.7+abc1234.dirty` when it was built from uncommitted changes, so a test build can
//! never be mistaken for a release. `ROOMTONE_BUILD_ID` overrides the identifier.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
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
            format!("{sha}.dirty")
        } else {
            sha
        }
    };
    println!("cargo:rustc-env=ROOMTONE_BUILD_ID={id}");
}
