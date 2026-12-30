//! Finding `pg_dump` and the like. An app started from the Finder has a bare
//! `PATH`, so the usual install folders are searched as well.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

#[derive(Debug, Clone)]
pub struct Tool {
    pub path: PathBuf,
    pub major: u32,
    pub mariadb: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolStatus {
    Ready { label: String },
    Unavailable { reason: String },
}

/// The major version in a `--version` answer, and whether it is MariaDB's.
pub fn parse_version(output: &str) -> Option<(u32, bool)> {
    let mariadb = output.contains("MariaDB");
    let version = if mariadb {
        output.split("-MariaDB").next()?.split_whitespace().last()?
    } else {
        let after = ["(PostgreSQL)", "Distrib", "Ver"]
            .iter()
            .find_map(|word| output.split_once(word))?
            .1;
        after.split_whitespace().next()?
    };
    let major = version.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((major.parse().ok()?, mariadb))
}

/// The tool and whether it is a finished release.
fn probe(dir: &Path, name: &str) -> Option<(Tool, bool)> {
    let path = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if !path.is_file() {
        return None;
    }
    let mut command = Command::new(&path);
    command.arg("--version");
    let output = crate::platform::no_window(&mut command).output().ok()?;
    let version = String::from_utf8_lossy(&output.stdout);
    let (major, mariadb) = parse_version(&version)?;
    let stable = !["alpha", "beta", "devel", "rc"].iter().any(|early| {
        version.contains(&format!("{major}{early}")) || version.contains(&format!("-{early}"))
    });
    Some((
        Tool {
            path,
            major,
            mariadb,
        },
        stable,
    ))
}

/// The tool in the folder chosen in Settings, else the best one in `dirs`: new
/// enough for a server of version `minimum`, then finished, then newest.
pub fn find_for(name: &str, extra: Option<&Path>, dirs: &[PathBuf], minimum: u32) -> Option<Tool> {
    extra
        .and_then(|dir| probe(dir, name))
        .map(|(tool, _)| tool)
        .or_else(|| {
            let rank = |(tool, stable): &(Tool, bool)| (tool.major >= minimum, *stable, tool.major);
            dirs.iter()
                .filter_map(|dir| probe(dir, name))
                .reduce(|best, next| {
                    if rank(&next) > rank(&best) {
                        next
                    } else {
                        best
                    }
                })
                .map(|(tool, _)| tool)
        })
}

#[cfg(test)]
pub fn find(name: &str, extra: Option<&Path>, dirs: &[PathBuf]) -> Option<Tool> {
    find_for(name, extra, dirs, 0)
}

/// Another tool from the same install as `tool`.
pub fn beside(tool: &Tool, name: &str) -> Option<Tool> {
    probe(tool.path.parent()?, name).map(|(found, _)| found)
}

/// Every folder in `parent`, with `bin` under each.
fn bins(parent: &str) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("bin"))
}

/// Where the PostgreSQL, MySQL and MariaDB installers put their programs.
pub fn windows_dirs(program_files: &Path) -> Vec<PathBuf> {
    let children = |dir: &Path| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    };
    let mariadb = children(program_files).filter(|dir| {
        dir.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("MariaDB"))
    });
    children(&program_files.join("PostgreSQL"))
        .chain(children(&program_files.join("MySQL")))
        .chain(mariadb)
        .map(|install| install.join("bin"))
        .filter(|bin| bin.is_dir())
        .collect()
}

pub fn default_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    // A relative entry would run whatever sits in the current folder.
    dirs.retain(|dir| dir.is_absolute());
    if cfg!(windows)
        && let Some(program_files) = std::env::var_os("ProgramFiles")
    {
        dirs.extend(windows_dirs(Path::new(&program_files)));
    }
    // Not on Windows, where "/usr/local/bin" is a folder on the current drive
    // that any user of the PC may create and put a program in.
    if cfg!(not(windows)) {
        for fixed in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/local/mysql/bin",
        ] {
            dirs.push(fixed.into());
        }
        dirs.extend(bins("/opt/homebrew/opt"));
        dirs.extend(bins("/usr/local/opt"));
        dirs.extend(bins("/Applications/Postgres.app/Contents/Versions"));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    dirs
}

/// Whether a found tool can be used on a server of major version `minimum`.
pub fn status(name: &str, tool: Option<Tool>, minimum: Option<u32>) -> ToolStatus {
    match (tool, minimum) {
        (None, _) => ToolStatus::Unavailable {
            reason: format!("{name} was not found"),
        },
        (Some(t), Some(server)) if t.major < server => ToolStatus::Unavailable {
            reason: format!("{name} {} is older than the server ({server})", t.major),
        },
        (Some(t), _) => ToolStatus::Ready {
            label: format!("{name} {}", t.major),
        },
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/transfer/schema_export/tools/find.rs"]
mod tests;
