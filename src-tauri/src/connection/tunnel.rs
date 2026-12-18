//! SSH tunnels, by running the system `ssh` with a local port forward.
//!
//! OpenSSH does the parts that are easy to get wrong: host key checking
//! (`accept-new` records a new server and refuses a changed key), the agent,
//! `~/.ssh/config`. A password or key passphrase is handed over through
//! `SSH_ASKPASS` and an environment variable of the child process, never on the
//! command line, where any user on the machine could read it with `ps`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

use crate::connection::config::{SshAuth, SshConfig};
use crate::error::{AppError, AppResult};

const SECRET_ENV: &str = "RECORDPRO_SSH_SECRET";

pub struct Tunnel {
    /// Held so the process is killed when the tunnel is dropped.
    _child: Child,
    pub local_port: u16,
}

/// `~/x` to the home folder; anything else is returned as is.
pub fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(path)
}

/// The arguments for `ssh`. Pure, so it can be tested without a server.
pub fn build_args(
    ssh: &SshConfig,
    local_port: u16,
    remote_host: &str,
    remote_port: u16,
    has_secret: bool,
    connect_timeout: u64,
) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-N".into(),
        "-T".into(),
        "-L".into(),
        format!("127.0.0.1:{local_port}:{remote_host}:{remote_port}"),
        "-p".into(),
        ssh.port.to_string(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-o".into(),
        format!("ConnectTimeout={connect_timeout}"),
        "-o".into(),
        format!("ServerAliveInterval={}", ssh.keepalive_secs.max(1)),
        "-o".into(),
        "ServerAliveCountMax=3".into(),
        "-o".into(),
        "NumberOfPasswordPrompts=1".into(),
    ];
    match ssh.auth {
        SshAuth::Password => {
            a.extend(
                [
                    "-o",
                    "PreferredAuthentications=password,keyboard-interactive",
                    "-o",
                    "PubkeyAuthentication=no",
                ]
                .map(String::from),
            );
        }
        SshAuth::Key | SshAuth::Agent => {
            a.extend(["-o", "PreferredAuthentications=publickey"].map(String::from));
            if ssh.auth == SshAuth::Key
                && let Some(key) = ssh.key_file.as_deref().filter(|k| !k.trim().is_empty())
            {
                a.push("-i".into());
                a.push(expand_home(key).to_string_lossy().into_owned());
                a.extend(["-o", "IdentitiesOnly=yes"].map(String::from));
            }
        }
    }
    // Without a secret to give, never wait on a prompt that nobody can answer.
    if !has_secret {
        a.extend(["-o", "BatchMode=yes"].map(String::from));
    }
    // `--` ends the options, so a destination can never be read as one.
    a.push("--".into());
    a.push(format!("{}@{}", ssh.user, ssh.host));
    a
}

/// A script that prints the secret from the environment. ssh runs it when it
/// needs a password or passphrase.
fn ensure_askpass(dir: &Path) -> AppResult<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("askpass.sh");
    let body = format!("#!/bin/sh\nprintf '%s\\n' \"${SECRET_ENV}\"\n");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, body)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(path)
}

fn free_local_port() -> AppResult<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

/// Process ids listening on a loopback TCP port, or `None` if they cannot be
/// found out (no `lsof`).
async fn listeners_on(port: u16) -> Option<Vec<u32>> {
    let out = Command::new("lsof")
        .args([
            "-nP",
            "-t",
            "-sTCP:LISTEN",
            &format!("-iTCP@127.0.0.1:{port}"),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    // lsof exits 1 when nothing matches, which is an answer, not a failure.
    if !out.status.success() && out.status.code() != Some(1) {
        return None;
    }
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect(),
    )
}

/// Whether `ssh_pid` is the only thing listening on `port`. The port was free
/// when we picked it, but another local process could have taken it before ssh
/// bound it; connecting to that process would hand it the database password.
/// ssh itself exits on a failed bind (`ExitOnForwardFailure`), so this guards
/// the narrow case where both end up listening.
fn only_listener(found: Option<Vec<u32>>, ssh_pid: Option<u32>) -> bool {
    match (found, ssh_pid) {
        (Some(pids), Some(me)) => !pids.is_empty() && pids.iter().all(|p| *p == me),
        // Cannot tell: rely on ssh's own bind check.
        _ => true,
    }
}

pub async fn open(
    ssh: &SshConfig,
    remote_host: &str,
    remote_port: u16,
    secret: Option<&str>,
    askpass_dir: &Path,
    connect_timeout: u64,
) -> AppResult<Tunnel> {
    let local_port = free_local_port()?;
    let args = build_args(
        ssh,
        local_port,
        remote_host,
        remote_port,
        secret.is_some(),
        connect_timeout,
    );

    let mut cmd = Command::new("ssh");
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(secret) = secret {
        cmd.env(SECRET_ENV, secret)
            .env("SSH_ASKPASS", ensure_askpass(askpass_dir)?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            // Older ssh only uses the askpass program when DISPLAY is set.
            .env("DISPLAY", "recordpro");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Tunnel(format!("could not run ssh: {e}")))?;

    // Keep draining ssh's stderr while it runs, so the pipe never fills; the
    // text is kept (capped) for the error message if ssh gives up.
    let stderr = child.stderr.take().expect("stderr is piped");
    let log = Arc::new(Mutex::new(String::new()));
    {
        let log = Arc::clone(&log);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut log = log
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if log.len() < 8192 {
                    log.push_str(&line);
                    log.push('\n');
                }
            }
        });
    }

    let deadline = Instant::now() + Duration::from_secs(connect_timeout + 5);
    loop {
        if let Some(status) = child.try_wait()? {
            // Let the reader finish what ssh wrote before it exited.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let text = log
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            return Err(AppError::Tunnel(describe_failure(&text, status.code())));
        }
        if TcpStream::connect(("127.0.0.1", local_port)).await.is_ok() {
            // The probe above opened and closed a connection to whoever is
            // listening, so check who that is before anything real is sent.
            if !only_listener(listeners_on(local_port).await, child.id()) {
                return Err(AppError::Tunnel(format!(
                    "port {local_port} on this machine is in use by another program; not using it. Try again."
                )));
            }
            return Ok(Tunnel {
                _child: child,
                local_port,
            });
        }
        if Instant::now() >= deadline {
            return Err(AppError::Tunnel(format!(
                "timed out after {connect_timeout} s waiting for the tunnel to open"
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The last meaningful line ssh printed, or the exit code.
fn describe_failure(stderr: &str, code: Option<i32>) -> String {
    stderr
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .map(String::from)
        .unwrap_or_else(|| {
            format!(
                "ssh exited with status {}",
                code.map_or("unknown".into(), |c| c.to_string())
            )
        })
}

#[cfg(test)]
mod tests {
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
            build_args(&ssh(SshAuth::Key), 1, "h", 1, false, 10)
                .contains(&"BatchMode=yes".to_string())
        );
        assert!(
            !build_args(&ssh(SshAuth::Key), 1, "h", 1, true, 10)
                .contains(&"BatchMode=yes".to_string())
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
}
