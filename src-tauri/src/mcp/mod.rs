//! What an AI assistant connected through `--mcp` may do.

pub mod approval;
pub(crate) mod grant;
pub mod paths;
pub mod query;
pub mod server;
pub mod service;
pub mod socket;

/// Answer an assistant over standard input and output until it goes away.
pub fn run_stdio() -> Result<(), String> {
    #[cfg(unix)]
    clean_environment();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let done = runtime.block_on(async {
        let dir = paths::data_dir();
        // Never `open_or_replace`: the app may have the file open.
        let history = crate::storage::history::History::open(&dir.join("history.sqlite"))
            .await
            .map_err(|e| format!("The query history could not be opened: {e}"))?;
        let service = service::Service::new(
            dir.clone(),
            std::sync::Arc::new(crate::storage::secrets::Keychain),
            history,
            std::sync::Arc::new(service::Unattended),
        );
        let service = std::sync::Arc::new(service);
        let local = server::Local {
            service: service.clone(),
            session: uuid::Uuid::new_v4().to_string(),
        };
        let handler = std::sync::Arc::new(socket::Relay::new(dir, local));
        let served = tokio::select! {
            served = server::serve(tokio::io::stdin(), tokio::io::stdout(), handler) => served,
            () = told_to_stop() => Ok(()),
        };
        // A statement left running on the server is stopped before leaving.
        service.cancel_all();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !service.idle() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
        served
    });
    // An `ssh` tunnel must not outlive this process.
    crate::cleanup::LEFT.run();
    // A read of standard input may still be waiting on its own thread.
    runtime.shutdown_background();
    done
}

/// What `--mcp` keeps of the environment it was started in.
#[cfg(any(unix, test))]
fn kept(name: &str) -> bool {
    matches!(
        name,
        "HOME"
            | "USER"
            | "LOGNAME"
            | "TMPDIR"
            | "LANG"
            | "LC_ALL"
            | "LC_CTYPE"
            | "SSH_AUTH_SOCK"
            | "XDG_DATA_HOME"
            | "XDG_RUNTIME_DIR"
            | "DBUS_SESSION_BUS_ADDRESS"
    )
}

/// Whoever starts this process chooses its environment, and saved passwords are
/// used in it: `PG*` variables move a connection, `SSL_CERT_FILE` changes whom
/// it trusts, and `ssh`, handed the tunnel's password, is looked up in `PATH`.
/// (Windows is left alone: any program there can read saved passwords.)
#[cfg(unix)]
fn clean_environment() {
    let dropped: Vec<_> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| !name.to_str().is_some_and(kept))
        .collect();
    // SAFETY: nothing else is running yet; the runtime is built afterwards.
    unsafe {
        for name in dropped {
            std::env::remove_var(name);
        }
        std::env::set_var("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    }
}

/// Assistants often end a server with a signal rather than by closing it.
async fn told_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    }
    #[cfg(not(unix))]
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Listen for `--mcp` processes, for as long as the app is open.
pub async fn start_in_app(
    dir: std::path::PathBuf,
    approver: std::sync::Arc<dyn service::Approver>,
) -> crate::error::AppResult<std::sync::Arc<service::Service>> {
    let history = crate::storage::history::History::open(&dir.join("history.sqlite")).await?;
    let service = std::sync::Arc::new(service::Service::new(
        dir.clone(),
        std::sync::Arc::new(crate::storage::secrets::Keychain),
        history,
        approver,
    ));
    socket::listen(&dir, service.clone()).await?;
    Ok(service)
}

/// Why a request was not carried out, as the assistant is told it.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal(pub String);

impl Refusal {
    pub fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}

impl From<crate::error::AppError> for Refusal {
    fn from(e: crate::error::AppError) -> Self {
        Self(e.to_string())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/mod.rs"]
mod tests;
