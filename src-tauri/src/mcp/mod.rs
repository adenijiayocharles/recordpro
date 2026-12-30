//! What an AI assistant connected through `--mcp` may do.

pub(crate) mod grant;
pub mod paths;
pub mod query;
pub mod server;
pub mod service;
pub mod socket;

/// Answer an assistant over standard input and output until it goes away.
pub fn run_stdio() -> Result<(), String> {
    // Whoever starts this process chooses its environment, and `ssh` is handed
    // the tunnel's password, so only the system's own programs are used.
    #[cfg(unix)]
    // SAFETY: nothing else is running yet; the runtime is built below.
    unsafe {
        std::env::set_var("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    }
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
        let local = server::Local {
            service: std::sync::Arc::new(service),
            session: uuid::Uuid::new_v4().to_string(),
        };
        let handler = std::sync::Arc::new(socket::Relay::new(dir, local));
        tokio::select! {
            served = server::serve(tokio::io::stdin(), tokio::io::stdout(), handler) => served,
            () = told_to_stop() => Ok(()),
        }
    });
    // An `ssh` tunnel must not outlive this process.
    crate::cleanup::LEFT.run();
    // A read of standard input may still be waiting on its own thread.
    runtime.shutdown_background();
    done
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
pub async fn start_in_app(dir: std::path::PathBuf) -> crate::error::AppResult<()> {
    let history = crate::storage::history::History::open(&dir.join("history.sqlite")).await?;
    let service = service::Service::new(
        dir.clone(),
        std::sync::Arc::new(crate::storage::secrets::Keychain),
        history,
        std::sync::Arc::new(service::Unattended),
    );
    socket::listen(&dir, std::sync::Arc::new(service)).await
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
