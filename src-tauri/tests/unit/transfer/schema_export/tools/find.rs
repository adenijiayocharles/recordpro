#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

use super::*;

#[cfg(unix)]
fn fake(dir: &Path, name: &str, version: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn windows_installs_keep_their_tools_under_program_files() {
    let root = tempfile::tempdir().unwrap();
    for dir in [
        "PostgreSQL/17/bin",
        "MySQL/MySQL Server 8.4/bin",
        "MariaDB 11.4/bin",
        "Other/1/bin",
    ] {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
    }
    let mut found = windows_dirs(root.path());
    found.sort();
    assert_eq!(
        found,
        vec![
            root.path().join("MariaDB 11.4").join("bin"),
            root.path()
                .join("MySQL")
                .join("MySQL Server 8.4")
                .join("bin"),
            root.path().join("PostgreSQL").join("17").join("bin"),
        ]
    );
}

#[test]
fn versions_are_read_from_each_tools_own_wording() {
    for (output, expected) in [
        (
            "pg_dump (PostgreSQL) 18.1 (Postgres.app)",
            Some((18, false)),
        ),
        (
            "mysqldump  Ver 8.4.13 for macos15 on arm64 (Homebrew)",
            Some((8, false)),
        ),
        (
            "mysqldump  Ver 10.19 Distrib 11.4.2-MariaDB, for osx10.19 (arm64)",
            Some((11, true)),
        ),
        (
            "mariadb-dump from 11.4.2-MariaDB, client 10.19 for osx10.19 (arm64)",
            Some((11, true)),
        ),
        ("command not found", None),
    ] {
        assert_eq!(parse_version(output), expected, "{output}");
    }
}

#[cfg(unix)]
#[test]
fn the_settings_folder_wins_and_otherwise_the_newest() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, chosen) = (
        root.path().join("a"),
        root.path().join("b"),
        root.path().join("chosen"),
    );
    fake(&a, "pg_dump", "pg_dump (PostgreSQL) 15.4");
    let newest = fake(&b, "pg_dump", "pg_dump (PostgreSQL) 17.2");
    let picked = fake(&chosen, "pg_dump", "pg_dump (PostgreSQL) 16.0");
    let dirs = [a, b];
    assert_eq!(find("pg_dump", None, &dirs).unwrap().path, newest);
    assert_eq!(find("pg_dump", Some(&chosen), &dirs).unwrap().path, picked);
    // A folder without the tool does not hide the others.
    assert_eq!(
        find("pg_dump", Some(root.path()), &dirs).unwrap().path,
        newest
    );
    assert!(find("mysqldump", None, &dirs).is_none());
}

#[test]
fn a_tool_older_than_the_server_is_not_used() {
    let tool = |major| {
        Some(Tool {
            path: "/x/pg_dump".into(),
            major,
            mariadb: false,
        })
    };
    assert!(
        matches!(status("pg_dump", tool(15), Some(17)), ToolStatus::Unavailable { reason } if reason == "pg_dump 15 is older than the server (17)")
    );
    assert!(
        matches!(status("pg_dump", tool(18), Some(17)), ToolStatus::Ready { label } if label == "pg_dump 18")
    );
    assert!(
        matches!(status("mysqldump", None, None), ToolStatus::Unavailable { reason } if reason == "mysqldump was not found")
    );
}

#[cfg(unix)]
#[test]
fn a_beta_is_used_only_when_nothing_else_will_do() {
    let root = tempfile::tempdir().unwrap();
    let (old, stable, beta) = (
        root.path().join("old"),
        root.path().join("stable"),
        root.path().join("beta"),
    );
    fake(&old, "pg_dump", "pg_dump (PostgreSQL) 15.4");
    let settled = fake(&stable, "pg_dump", "pg_dump (PostgreSQL) 18.1");
    let early = fake(&beta, "pg_dump", "pg_dump (PostgreSQL) 19beta1");
    let dirs = [old, beta, stable];
    assert_eq!(find("pg_dump", None, &dirs).unwrap().path, settled);
    assert_eq!(find_for("pg_dump", None, &dirs, 19).unwrap().path, early);
}

#[cfg(unix)]
#[test]
fn a_companion_tool_comes_from_the_same_folder() {
    let root = tempfile::tempdir().unwrap();
    let (mine, newer) = (root.path().join("mine"), root.path().join("newer"));
    let dump = fake(&mine, "pg_dump", "pg_dump (PostgreSQL) 17.0");
    let restore = fake(&mine, "pg_restore", "pg_restore (PostgreSQL) 17.0");
    fake(&newer, "pg_restore", "pg_restore (PostgreSQL) 18.0");
    let dump = Tool {
        path: dump,
        major: 17,
        mariadb: false,
    };
    assert_eq!(beside(&dump, "pg_restore").unwrap().path, restore);
    assert!(beside(&dump, "psql").is_none());
}

#[test]
fn only_folders_named_in_full_are_searched() {
    let relative: Vec<PathBuf> = default_dirs()
        .into_iter()
        .filter(|dir| !dir.is_absolute())
        .collect();
    assert!(relative.is_empty(), "{relative:?}");
}
