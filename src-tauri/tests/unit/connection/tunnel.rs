use super::*;

fn ssh(auth: SshAuth) -> SshConfig {
    SshConfig {
        enabled: true,
        host: "bastion.example.com".into(),
        port: 2222,
        user: "deploy".into(),
        auth,
        key_file: Some("~/.ssh/id_ed25519".into()),
        keepalive_secs: 45,
    }
}

fn has_pair(args: &[String], a: &str, b: &str) -> bool {
    args.windows(2).any(|w| w[0] == a && w[1] == b)
}

#[test]
fn forwards_a_local_port_to_the_database() {
    let args = build_args(&ssh(SshAuth::Key), 54012, "db.internal", 5432, false, 10);
    assert!(has_pair(&args, "-L", "127.0.0.1:54012:db.internal:5432"));
    assert!(has_pair(&args, "-p", "2222"));
    assert_eq!(args.last().unwrap(), "deploy@bastion.example.com");
    assert!(args.contains(&"--".to_string()));
    assert!(args.contains(&"ServerAliveInterval=45".to_string()));
    assert!(args.contains(&"StrictHostKeyChecking=accept-new".to_string()));
    assert!(args.contains(&"ExitOnForwardFailure=yes".to_string()));
}

#[test]
fn the_destination_follows_a_double_dash() {
    let mut cfg = ssh(SshAuth::Agent);
    cfg.user = "-oProxyCommand=x".into();
    let args = build_args(&cfg, 1, "h", 1, false, 10);
    let n = args.len();
    assert_eq!(args[n - 2], "--");
    assert_eq!(args[n - 1], "-oProxyCommand=x@bastion.example.com");
}

#[test]
fn key_auth_uses_the_key_with_the_home_folder_expanded() {
    let args = build_args(&ssh(SshAuth::Key), 1, "h", 1, false, 10);
    let key = args
        .windows(2)
        .find(|w| w[0] == "-i")
        .map(|w| w[1].clone())
        .unwrap();
    assert!(!key.starts_with('~'), "{key}");
    assert!(key.ends_with(".ssh/id_ed25519"));
    assert!(args.contains(&"IdentitiesOnly=yes".to_string()));
}

#[test]
fn agent_auth_does_not_pin_a_key() {
    let args = build_args(&ssh(SshAuth::Agent), 1, "h", 1, false, 10);
    assert!(!args.contains(&"-i".to_string()));
}

#[test]
fn password_auth_disables_keys() {
    let args = build_args(&ssh(SshAuth::Password), 1, "h", 1, true, 10);
    assert!(args.contains(&"PubkeyAuthentication=no".to_string()));
    assert!(!args.contains(&"-i".to_string()));
}

#[test]
fn batch_mode_only_when_there_is_no_secret_to_give() {
    assert!(
        build_args(&ssh(SshAuth::Key), 1, "h", 1, false, 10).contains(&"BatchMode=yes".to_string())
    );
    assert!(
        !build_args(&ssh(SshAuth::Key), 1, "h", 1, true, 10).contains(&"BatchMode=yes".to_string())
    );
}

#[test]
fn the_secret_never_appears_in_the_arguments() {
    // build_args does not even receive the secret; this guards the signature.
    let args = build_args(&ssh(SshAuth::Password), 1, "h", 1, true, 10).join(" ");
    assert!(!args.contains("hunter2"));
}

#[test]
fn only_ssh_may_be_listening() {
    assert!(only_listener(Some(vec![42]), Some(42)));
    assert!(
        !only_listener(Some(vec![42, 7]), Some(42)),
        "a second listener is refused"
    );
    assert!(
        !only_listener(Some(vec![7]), Some(42)),
        "someone else's listener is refused"
    );
    assert!(!only_listener(Some(vec![]), Some(42)));
    assert!(
        only_listener(None, Some(42)),
        "no lsof: rely on ssh's bind check"
    );
}

#[tokio::test]
async fn lsof_finds_a_listener_by_pid() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let found = listeners_on(port).await;
    if let Some(pids) = found {
        assert_eq!(pids, vec![std::process::id()]);
    }
    drop(l);
    if let Some(pids) = listeners_on(port).await {
        assert!(pids.is_empty());
    }
}

#[test]
fn failure_text_is_the_last_real_line() {
    let text = "Warning: Permanently added 'x' to the list of known hosts.\ndeploy@x: Permission denied (publickey).\n";
    assert_eq!(
        describe_failure(text, Some(255)),
        "deploy@x: Permission denied (publickey)."
    );
    assert_eq!(
        describe_failure("", Some(255)),
        "ssh exited with status 255"
    );
}

#[test]
fn netstat_names_who_listens_on_a_loopback_port() {
    // The state is translated on a non-English Windows; the empty peer is not.
    let text = "\r\nActive Connections\r\n\r\n  Proto  Local Address  Foreign Address  State  PID\r\n\
        \x20 TCP    127.0.0.1:5432     0.0.0.0:0          ABHOEREN      42\r\n\
        \x20 TCP    127.0.0.1:5432     127.0.0.1:50000    ESTABLISHED   7\r\n\
        \x20 TCP    127.0.0.1:50000    127.0.0.1:5432     ESTABLISHED   9\r\n\
        \x20 TCP    127.0.0.1:54321    0.0.0.0:0          LISTENING     11\r\n";
    assert_eq!(netstat_listeners(text, 5432), vec![42]);
    assert!(netstat_listeners(text, 1).is_empty());
}

#[cfg(unix)]
#[test]
fn askpass_script_prints_the_environment_secret() {
    let dir = tempfile::tempdir().unwrap();
    let path = ensure_askpass(dir.path()).unwrap();
    let out = std::process::Command::new(&path)
        .env(SECRET_ENV, "s3cret with spaces")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "s3cret with spaces\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}

/// Nothing listens on port 1 of this machine, so ssh to it must fail fast
/// and the error must reach the caller instead of hanging.
#[tokio::test]
async fn a_refused_connection_is_reported_not_hung() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ssh(SshAuth::Agent);
    cfg.host = "127.0.0.1".into();
    cfg.port = 1;
    let started = Instant::now();
    let err = match open(&cfg, "db.internal", 5432, None, dir.path(), 5).await {
        Err(e) => e.to_string(),
        Ok(_) => panic!("a tunnel to a closed port cannot open"),
    };
    assert!(err.starts_with("SSH tunnel: "), "{err}");
    assert!(started.elapsed() < Duration::from_secs(8));
}

/// Needs a real sshd: set RECORDPRO_TEST_SSH_PORT and RECORDPRO_TEST_SSH_KEY
/// (a key it accepts for the current user). Forwards to the sshd itself and
/// reads its banner back through the tunnel.
#[tokio::test]
async fn live_tunnel_forwards_to_the_remote_side() {
    use tokio::io::AsyncReadExt;
    let (Ok(port), Ok(key)) = (
        std::env::var("RECORDPRO_TEST_SSH_PORT"),
        std::env::var("RECORDPRO_TEST_SSH_KEY"),
    ) else {
        return;
    };
    let port: u16 = port.parse().unwrap();
    let mut cfg = ssh(SshAuth::Key);
    cfg.host = "127.0.0.1".into();
    cfg.port = port;
    cfg.user = std::env::var("USER").unwrap();
    cfg.key_file = Some(key);
    let dir = tempfile::tempdir().unwrap();
    let t = open(&cfg, "127.0.0.1", port, None, dir.path(), 10)
        .await
        .expect("tunnel opens");
    assert_ne!(t.local_port, 0);
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", t.local_port))
        .await
        .unwrap();
    let mut buf = [0u8; 8];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf[..4], b"SSH-", "the banner came through the tunnel");

    // Dropping the tunnel closes the forward.
    let p = t.local_port;
    drop(t);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", p))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_tunnel_whose_ssh_has_exited_is_not_open() {
    let child = Command::from(crate::platform::sleeper())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let tunnel = Tunnel::over(child, 1);
    assert!(tunnel.is_open());
    crate::platform::kill(pid).status().unwrap();
    for _ in 0..50 {
        if !tunnel.is_open() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the dead tunnel still counts as open");
}

#[tokio::test]
async fn the_port_of_a_dead_tunnel_is_not_left_for_another_program() {
    use tokio::io::AsyncReadExt;
    let port = free_local_port().unwrap();
    let child = Command::from(crate::platform::quick()).spawn().unwrap();
    let tunnel = Tunnel::over(child, port);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!tunnel.is_open());
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_err(),
        "anyone could take the port"
    );
    // A client that tries to reconnect is hung up on before it sends anything.
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let read = tokio::time::timeout(Duration::from_secs(2), client.read(&mut [0u8; 8]))
        .await
        .expect("left waiting");
    assert!(matches!(read, Ok(0) | Err(_)));
    drop(tunnel);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "the port is given back"
    );
}

#[tokio::test]
async fn a_port_already_taken_is_claimed_as_soon_as_it_is_free() {
    let squatter = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = squatter.local_addr().unwrap().port();
    let tunnel = Tunnel::over(
        Command::from(crate::platform::quick()).spawn().unwrap(),
        port,
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(squatter);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_err(),
        "the watcher gave up"
    );
    drop(tunnel);
}
