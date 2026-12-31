//! The open app listens here, and `--mcp` passes its calls on to it, so that
//! the user sees them and can approve them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, oneshot};
use tokio_util::sync::CancellationToken;

use super::Refusal;
use super::server::{Handler, Local};
use super::service::{Call, Service};
use crate::error::AppResult;

/// One line each way. `id` pairs a reply with its request, since a query can be
/// waiting for approval while other calls go through.
#[derive(Serialize, Deserialize)]
struct Request {
    id: u64,
    #[serde(default)]
    client: String,
    /// Left out to give up on the call with this `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call: Option<Call>,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ok: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    err: Option<String>,
}

fn line(message: &impl Serialize) -> Option<Vec<u8>> {
    let mut bytes = serde_json::to_vec(message).ok()?;
    bytes.push(b'\n');
    Some(bytes)
}

/// Answer one `--mcp` process until it goes away.
async fn answer<S>(stream: S, service: Arc<Service>)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let session = uuid::Uuid::new_v4().to_string();
    let (read, write) = tokio::io::split(stream);
    let write = Arc::new(Mutex::new(write));
    let mut lines = BufReader::new(read).lines();
    // What is under way for this process; hanging up cancels all of it.
    let gone = CancellationToken::new();
    let under_way: Arc<std::sync::Mutex<HashMap<u64, CancellationToken>>> = Default::default();
    while let Ok(Some(text)) = lines.next_line().await {
        let Ok(request) = serde_json::from_str::<Request>(&text) else {
            break;
        };
        let mut jobs = under_way.lock().unwrap_or_else(|e| e.into_inner());
        let Some(call) = request.call else {
            if let Some(cancel) = jobs.get(&request.id) {
                cancel.cancel();
            }
            continue;
        };
        let cancel = gone.child_token();
        jobs.insert(request.id, cancel.clone());
        drop(jobs);
        let under_way = under_way.clone();
        let (service, write, session) = (service.clone(), write.clone(), session.clone());
        // Left to finish even if the connection closes, so that a running
        // statement is stopped and tidied up as usual.
        tokio::spawn(async move {
            let answered = service
                .handle_until(&session, &request.client, call, cancel)
                .await;
            under_way
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&request.id);
            let (ok, err) = match answered {
                Ok(value) => (Some(value), None),
                Err(Refusal(why)) => (None, Some(why)),
            };
            let reply = Reply {
                id: request.id,
                ok,
                err,
            };
            if let Some(bytes) = line(&reply) {
                let _ = write.lock().await.write_all(&bytes).await;
            }
        });
    }
    gone.cancel();
    service.session_ended(&session);
}

#[cfg(unix)]
fn socket_path(dir: &Path) -> PathBuf {
    dir.join("mcp.sock")
}

/// Start answering `--mcp` processes that use the data folder `dir`. Returns
/// once it can be reached; it then serves for as long as the runtime lasts.
#[cfg(unix)]
pub async fn listen(dir: &Path, service: Arc<Service>) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = socket_path(dir);
    // A crash leaves the file behind. One that answers belongs to another
    // copy of the app, which keeps it.
    if tokio::net::UnixStream::connect(&path).await.is_ok() {
        return Err(crate::error::AppError::Invalid(
            "Another RecordPro is already answering assistants".into(),
        ));
    }
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(answer(stream, service.clone()));
                }
                // Out of file handles, say: wait rather than spin.
                Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            }
        }
    });
    Ok(())
}

/// Where the Windows pipe's name is kept.
#[cfg(any(windows, test))]
const PIPE_FILE: &str = "mcp.pipe";

#[cfg(any(windows, test))]
const PIPE_PREFIX: &str = r"\\.\pipe\recordpro-mcp-";

/// A pipe's name is visible to everyone on the computer, so it must not be one
/// another user can claim first: a new random one each launch, kept in the
/// user's own data folder.
#[cfg(any(windows, test))]
fn new_pipe_name(dir: &Path) -> std::io::Result<String> {
    let name = format!("{PIPE_PREFIX}{}", uuid::Uuid::new_v4().simple());
    std::fs::write(dir.join(PIPE_FILE), &name)?;
    Ok(name)
}

#[cfg(any(windows, test))]
fn read_pipe_name(dir: &Path) -> Option<String> {
    let name = std::fs::read_to_string(dir.join(PIPE_FILE)).ok()?;
    name.starts_with(PIPE_PREFIX).then_some(name)
}

#[cfg(windows)]
pub async fn listen(dir: &Path, service: Arc<Service>) -> AppResult<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let name = new_pipe_name(dir)?;
    // Removed when the app quits, so that nobody else can take the name after.
    static LISTED: std::sync::OnceLock<crate::cleanup::Guard> = std::sync::OnceLock::new();
    LISTED
        .get_or_init(|| crate::cleanup::LEFT.add(crate::cleanup::Left::Path(dir.join(PIPE_FILE))));
    // Failing when the name is taken keeps another program from being it.
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&name)?;
    tokio::spawn(async move {
        loop {
            if server.connect().await.is_err() {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
            let Ok(next) = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&name)
            else {
                return;
            };
            let connected = std::mem::replace(&mut server, next);
            tokio::spawn(answer(connected, service.clone()));
        }
    });
    Ok(())
}

type Writer = Box<dyn AsyncWrite + Send + Unpin>;
type Waiting = Arc<std::sync::Mutex<Option<HashMap<u64, oneshot::Sender<Reply>>>>>;

/// The `--mcp` end of a connection to the app.
pub struct Forwarder {
    write: Mutex<Writer>,
    /// Who is waiting for which reply; `None` once the app has gone.
    waiting: Waiting,
    next: AtomicU64,
    reader: tokio::task::JoinHandle<()>,
}

impl Forwarder {
    fn over<S>(stream: S) -> Self
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (read, write) = tokio::io::split(stream);
        let waiting: Waiting = Arc::new(std::sync::Mutex::new(Some(HashMap::new())));
        let theirs = waiting.clone();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(text)) = lines.next_line().await {
                let Ok(reply) = serde_json::from_str::<Reply>(&text) else {
                    break;
                };
                let mut waiting = theirs.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(to) = waiting.as_mut().and_then(|w| w.remove(&reply.id)) {
                    let _ = to.send(reply);
                }
            }
            // Dropping the senders wakes everyone who was still waiting.
            theirs.lock().unwrap_or_else(|e| e.into_inner()).take();
        });
        Self {
            write: Mutex::new(Box::new(write)),
            waiting,
            next: AtomicU64::new(1),
            reader,
        }
    }

    fn closed(&self) -> bool {
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
    }

    async fn send(
        &self,
        client: &str,
        call: Call,
        cancel: CancellationToken,
    ) -> Result<Value, Refusal> {
        // Nothing is sent again: the app may have run it before it went.
        let lost =
            || Refusal::new("RecordPro closed while this was running. It was not run again.");
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (to, from) = oneshot::channel();
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .ok_or_else(lost)?
            .insert(id, to);
        let request = Request {
            id,
            client: client.into(),
            call: Some(call),
        };
        self.write(&request).await.ok_or_else(lost)?;
        tokio::pin!(from);
        let reply = tokio::select! {
            reply = &mut from => reply,
            () = cancel.cancelled() => {
                let stop = Request { id, client: String::new(), call: None };
                self.write(&stop).await.ok_or_else(lost)?;
                from.await
            }
        }
        .map_err(|_| lost())?;
        match reply.err {
            Some(why) => Err(Refusal(why)),
            None => Ok(reply.ok.unwrap_or(Value::Null)),
        }
    }
}

impl Forwarder {
    async fn write(&self, request: &Request) -> Option<()> {
        let bytes = line(request)?;
        self.write.lock().await.write_all(&bytes).await.ok()
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        // Both halves go, so the app sees the connection close.
        self.reader.abort();
    }
}

impl Handler for Forwarder {
    fn call<'a>(&'a self, client: &'a str, call: Call) -> BoxFuture<'a, Result<Value, Refusal>> {
        Box::pin(self.send(client, call, CancellationToken::new()))
    }

    fn call_until<'a>(
        &'a self,
        client: &'a str,
        call: Call,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<Value, Refusal>> {
        Box::pin(self.send(client, call, cancel))
    }
}

/// The app, if one is listening for this data folder.
#[cfg(unix)]
pub async fn connect(dir: &Path) -> Option<Forwarder> {
    let stream = tokio::net::UnixStream::connect(socket_path(dir))
        .await
        .ok()?;
    Some(Forwarder::over(stream))
}

#[cfg(windows)]
pub async fn connect(dir: &Path) -> Option<Forwarder> {
    use tokio::net::windows::named_pipe::ClientOptions;
    const PIPE_BUSY: i32 = 231;
    let name = read_pipe_name(dir)?;
    for _ in 0..20 {
        match ClientOptions::new().open(&name) {
            Ok(pipe) => return Some(Forwarder::over(pipe)),
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(_) => break,
        }
    }
    None
}

/// What `--mcp` uses: the app when it is open, else this process.
pub struct Relay {
    dir: PathBuf,
    local: Local,
    app: Mutex<Option<Arc<Forwarder>>>,
}

impl Relay {
    pub fn new(dir: PathBuf, local: Local) -> Self {
        Self {
            dir,
            local,
            app: Mutex::new(None),
        }
    }

    async fn app(&self) -> Option<Arc<Forwarder>> {
        let mut app = self.app.lock().await;
        if app.as_ref().is_none_or(|f| f.closed()) {
            *app = connect(&self.dir).await.map(Arc::new);
        }
        app.clone()
    }
}

impl Handler for Relay {
    fn call<'a>(&'a self, client: &'a str, call: Call) -> BoxFuture<'a, Result<Value, Refusal>> {
        self.call_until(client, call, CancellationToken::new())
    }

    fn call_until<'a>(
        &'a self,
        client: &'a str,
        call: Call,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<Value, Refusal>> {
        Box::pin(async move {
            match self.app().await {
                Some(app) => app.call_until(client, call, cancel).await,
                None => self.local.call_until(client, call, cancel).await,
            }
        })
    }
}

#[cfg(test)]
#[path = "../../tests/unit/mcp/socket.rs"]
mod tests;
