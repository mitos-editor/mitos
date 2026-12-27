//! Single-use connections keep framing and cancellation independent per caller.

use crate::{Request, Response};
use anyhow::{bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File},
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    task::JoinSet,
    time::timeout,
};

#[cfg(unix)]
#[path = "transport/unix.rs"]
mod local;
#[cfg(windows)]
#[path = "transport/windows.rs"]
mod local;

#[cfg(test)]
mod tests;

pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_REPLY_BYTES: usize = 4 * MAX_REQUEST_BYTES;
const MAX_CLIENTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(10);

fn endpoint(directory: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        (1..=32).contains(&name.len())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
        "use 1–32 ASCII letters, digits, underscores or hyphens for the listener name"
    );
    // Prefix even on Windows, where e.g. CON is a reserved filename.
    Ok(directory.join(format!("ms-{name}")))
}

/// Contact an existing editor. The client never starts an editor or creates files.
pub async fn call(directory: &Path, name: &str, request: &Request) -> Result<Response> {
    let path = endpoint(directory, name)?;
    timeout(TIMEOUT + Duration::from_secs(2), async {
        let mut stream = local::connect(&path)
            .await
            .with_context(|| format!("could not connect to Mitos listener '{name}'"))?;
        write(&mut stream, encode(request, MAX_REQUEST_BYTES)?).await?;
        match read(&mut stream, MAX_REPLY_BYTES).await? {
            Response::Error(message) => bail!("{message}"),
            response => Ok(response),
        }
    })
    .await
    .context("Mitos did not respond in time")?
}

/// Holds the name until the endpoint has been removed. The lock file stays
/// in place so two processes cannot race to lock different inodes.
pub struct Listener {
    listener: local::Listener,
    path: PathBuf,
    _lock: File,
}

impl Listener {
    pub fn bind(directory: &Path, name: &str) -> Result<Self> {
        let path = endpoint(directory, name)?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(directory)?;
        local::check_directory(directory)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.try_lock()
            .with_context(|| format!("cannot claim Mitos listener '{name}'"))?;
        let listener = local::Listener::bind(&path)?;
        Ok(Self {
            listener,
            path,
            _lock: lock,
        })
    }

    /// Dropping this future closes the listener and cancels outstanding requests.
    pub async fn serve<F, Fut>(mut self, handle: F)
    where
        F: Fn(Request) -> Fut + Clone + Send + 'static,
        Fut: Future<Output = Result<Response>> + Send + 'static,
    {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                _ = clients.join_next(), if !clients.is_empty() => {}
                connection = self.listener.accept(), if clients.len() < MAX_CLIENTS => {
                    let Ok(stream) = connection else {
                        // A transient accept error must not terminate the editor or spin.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    let handle = handle.clone();
                    clients.spawn(async move {
                        let _ = timeout(TIMEOUT, serve_one(stream, handle)).await;
                    });
                }
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

async fn serve_one<S, F, Fut>(mut stream: S, handle: F) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Request) -> Fut,
    Fut: Future<Output = Result<Response>>,
{
    let result = match read(&mut stream, MAX_REQUEST_BYTES).await {
        Ok(request) => {
            // The client keeps its end open until it has the reply. Dropping
            // the handler on disconnect also cancels any queued editor work.
            tokio::select! {
                biased;
                _ = stream.read_u8() => return Ok(()),
                result = handle(request) => result,
            }
        }
        Err(error) => Err(error),
    };
    let reply = result.unwrap_or_else(|error| Response::Error(error.to_string()));
    let bytes = encode(&reply, MAX_REPLY_BYTES).unwrap_or_else(|_| {
        br#"{"error":"Mitos could not encode the reply within 4 MiB"}"#.to_vec()
    });
    write(&mut stream, bytes).await
}

async fn read<T: DeserializeOwned>(stream: impl AsyncRead + Unpin, limit: usize) -> Result<T> {
    let mut bytes = Vec::new();
    let mut reader = BufReader::new(stream.take((limit + 1) as u64));
    reader.read_until(b'\n', &mut bytes).await?;
    ensure!(bytes.len() <= limit, "remote message too large");
    ensure!(bytes.last() == Some(&b'\n'), "incomplete remote message");
    Ok(serde_json::from_slice(&bytes)?)
}

fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() < limit, "remote message too large");
    Ok(bytes)
}

async fn write(stream: &mut (impl AsyncWrite + Unpin), mut bytes: Vec<u8>) -> Result<()> {
    bytes.push(b'\n');
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}
