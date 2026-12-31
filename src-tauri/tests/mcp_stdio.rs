//! The built program, started the way an assistant starts it.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn the_program_answers_as_an_mcp_server_and_leaves_when_its_input_ends() {
    // Its own home, so that it does not touch this computer's app data.
    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_recordpro"))
        .arg("--mcp")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("APPDATA", home.path())
        .env("XDG_DATA_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    let mut to = child.stdin.take().unwrap();
    let from = child.stdout.take().unwrap();
    let (said, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            let _ = said.send(line);
        }
    });
    writeln!(
        to,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"test","version":"1"}}}}}}"#
    )
    .unwrap();

    let reply = heard.recv_timeout(Duration::from_secs(20));
    if reply.is_err() {
        let _ = child.kill();
    }
    let reply = reply.expect("no reply to initialize");
    assert!(reply.contains(r#""name":"recordpro""#), "{reply}");

    drop(to);
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            break;
        }
        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("still running after its input ended");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
