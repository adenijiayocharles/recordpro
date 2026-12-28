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
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::connection::config::{SshAuth, SshConfig};
use crate::error::{AppError, AppResult};

const SECRET_ENV: &str = "RECORDPRO_SSH_SECRET";
/// Set for `ssh` on Windows, so that the app it runs to ask for the secret
/// prints it instead of opening.
const ASKPASS_ENV: &str = "RECORDPRO_ASKPASS";

/// Print the tunnel's secret if this run of the app is `ssh` asking for it.
pub fn answer_askpass() -> bool {
    if std::env::var_os(ASKPASS_ENV).is_none() {
        return false;
    }
    println!("{}", std::env::var(SECRET_ENV).unwrap_or_default());
    true
}

pub struct Tunnel {
    /// Owns `ssh`, so aborting it kills the process.
    watcher: JoinHandle<()>,
    /// True once `ssh` has exited.
    died: watch::Receiver<bool>,
    pub local_port: u16,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

pub use crate::platform::expand_home;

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

/// The program `ssh` runs when it needs the password or passphrase. Windows
/// cannot run a script there, so it is the app itself.
#[cfg(windows)]
fn askpass_program(_dir: &Path) -> AppResult<PathBuf> {
    Ok(std::env::current_exe()?)
}

#[cfg(not(windows))]
fn askpass_program(dir: &Path) -> AppResult<PathBuf> {
    ensure_askpass(dir)
}

/// A script that prints the secret from the environment.
#[cfg(not(windows))]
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
#[cfg(not(windows))]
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

#[cfg(windows)]
async fn listeners_on(port: u16) -> Option<Vec<u32>> {
    let mut netstat = Command::new("netstat");
    netstat
        .args(["-ano", "-p", "TCP"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    crate::platform::no_window(netstat.as_std_mut());
    let out = netstat.output().await.ok()?;
    out.status
        .success()
        .then(|| netstat_listeners(&String::from_utf8_lossy(&out.stdout), port))
}

/// The processes `netstat -ano` shows listening on a loopback port. A listener
/// is told by its empty peer, because the state's name is translated.
#[cfg(any(windows, test))]
fn netstat_listeners(output: &str, port: u16) -> Vec<u32> {
    let local = format!("127.0.0.1:{port}");
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields[..] {
                ["TCP", at, "0.0.0.0:0", .., pid] if at == local => pid.parse().ok(),
                _ => None,
            }
        })
        .collect()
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

impl Tunnel {
    /// Watch over a running `ssh`. When it exits its port is free again, and
    /// a client reconnecting there would hand the database password to
    /// whatever took it. So the port is taken over at once, and held until
    /// this is dropped, hanging up on everyone who calls.
    pub(crate) fn over(mut child: Child, local_port: u16) -> Self {
        let (report, died) = watch::channel(false);
        let listed = crate::cleanup::process(child.id());
        let watcher = tokio::spawn(async move {
            // An error means the process cannot be followed, which is as bad.
            let _ = child.wait().await;
            drop(listed);
            let _ = report.send(true);
            let pause = || tokio::time::sleep(Duration::from_millis(50));
            // Neither step gives up: a port that is let go of can be taken.
            let holder = loop {
                match TcpListener::bind(("127.0.0.1", local_port)).await {
                    Ok(holder) => break holder,
                    Err(_) => pause().await,
                }
            };
            loop {
                match holder.accept().await {
                    Ok((caller, _)) => drop(caller),
                    Err(_) => pause().await,
                }
            }
        });
        Self {
            watcher,
            died,
            local_port,
        }
    }

    /// Whether `ssh` is still running. It exits when the server stops answering
    /// (`ServerAliveInterval`), and the forwarded port goes with it.
    pub fn is_open(&self) -> bool {
        !*self.died.borrow()
    }

    /// Resolves when `ssh` exits, with `true`; with `false` if the tunnel is
    /// dropped first.
    pub fn closed(&self) -> impl Future<Output = bool> + Send + 'static {
        let mut died = self.died.clone();
        async move { died.wait_for(|dead| *dead).await.is_ok() }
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
    crate::platform::no_window(cmd.as_std_mut());
    if let Some(secret) = secret {
        cmd.env(SECRET_ENV, secret)
            .env("SSH_ASKPASS", askpass_program(askpass_dir)?)
            .env(ASKPASS_ENV, "1")
            .env("SSH_ASKPASS_REQUIRE", "force")
            // Older ssh only uses the askpass program when DISPLAY is set.
            .env("DISPLAY", "recordpro");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Tunnel(format!("could not run ssh: {e}")))?;

    // Quitting while the tunnel is still opening must stop `ssh` too.
    let _opening = crate::cleanup::process(child.id());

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
            return Ok(Tunnel::over(child, local_port));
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
#[path = "../../tests/unit/connection/tunnel.rs"]
mod tests;
