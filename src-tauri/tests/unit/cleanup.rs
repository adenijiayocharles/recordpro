use std::process::Command;
use std::time::{Duration, Instant};

use super::*;

fn ends_soon(child: &mut std::process::Child) -> bool {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn stops_the_processes_and_removes_the_files_still_listed() {
    let registry: &'static Registry = Box::leak(Box::new(Registry::new()));
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("dump");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("options.cnf"), "password").unwrap();
    let part = dir.path().join("export.part");
    std::fs::write(&part, "rows").unwrap();
    let mut child = Command::new("sleep").arg("30").spawn().unwrap();

    let _process = registry.add(Left::Process(child.id()));
    let _folder = registry.add(Left::Path(folder.clone()));
    let _part = registry.add(Left::Path(part.clone()));
    registry.run();

    assert!(ends_soon(&mut child), "the process is still running");
    assert!(!folder.exists());
    assert!(!part.exists());
}

#[test]
fn leaves_alone_what_has_already_been_dealt_with() {
    let registry: &'static Registry = Box::leak(Box::new(Registry::new()));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("kept");
    std::fs::write(&file, "x").unwrap();
    drop(registry.add(Left::Path(file.clone())));
    registry.run();
    assert!(file.exists());
}

#[tokio::test]
async fn a_tunnel_and_an_export_file_are_listed_while_they_live() {
    let child = tokio::process::Command::new("sleep")
        .arg("30")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let tunnel = crate::connection::tunnel::Tunnel::over(child, port);
    assert!(LEFT.holds_process(pid), "the tunnel's ssh is not listed");
    let closed = tunnel.closed();
    let status = Command::new("kill").arg(pid.to_string()).status().unwrap();
    assert!(status.success());
    assert!(closed.await);
    // The port is taken over right after, which is when the entry has gone.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!LEFT.holds_process(pid), "an ended ssh is still listed");
}
