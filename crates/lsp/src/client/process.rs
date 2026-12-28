//! Language-server process startup, initialization, and shutdown.

use super::{capabilities, workspace::workspace_for_uri, Client};
use crate::{jsonrpc, lsp, transport::Transport, Call, Error, LanguageServerId, Result};
use log::info;
use parking_lot::Mutex;
use serde_json::Value;
use std::{
    ffi::OsStr,
    path::PathBuf,
    process::Stdio,
    sync::{atomic::AtomicU64, OnceLock},
};
use tokio::{
    io::{BufReader, BufWriter},
    process::Command,
    sync::{mpsc::UnboundedReceiver, OnceCell},
};

impl Client {
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    /// Spawns a language server and starts its JSON-RPC transport.
    ///
    /// The caller must subsequently call [`Self::initialize`]. The returned
    /// receiver carries server-originated calls. Until initialization succeeds,
    /// the transport queues requests and discards ordinary notifications.
    pub fn start(
        cmd: &str,
        args: &[String],
        config: Option<Value>,
        server_environment: impl IntoIterator<Item = (impl AsRef<OsStr>, impl AsRef<OsStr>)>,
        root_path: PathBuf,
        root_uri: Option<lsp::Url>,
        id: LanguageServerId,
        name: String,
        req_timeout: u64,
    ) -> Result<(Self, UnboundedReceiver<(LanguageServerId, Call)>)> {
        info!("Starting lsp {name:?} in root {root_path:?}");
        // Resolve path to the binary
        let cmd = stdx::env::which(cmd)?;

        let process = Command::new(cmd)
            .envs(server_environment)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(&root_path)
            // make sure the process is reaped on drop
            .kill_on_drop(true)
            .spawn();

        let mut process = process?;

        // TODO: do we need bufreader/writer here? or do we use async wrappers on unblock?
        let writer = BufWriter::new(process.stdin.take().expect("Failed to open stdin"));
        let reader = BufReader::new(process.stdout.take().expect("Failed to open stdout"));
        let stderr = BufReader::new(process.stderr.take().expect("Failed to open stderr"));

        let connection = Transport::start(reader, writer, stderr, id, name.clone());

        let workspace_folders = root_uri
            .clone()
            .map(|root| vec![workspace_for_uri(root)])
            .unwrap_or_default();

        let client = Self {
            id,
            name,
            _process: process,
            server_tx: connection.sender,
            pending_requests: connection.requests,
            request_counter: AtomicU64::new(0),
            capabilities: OnceLock::new(),
            initialization: OnceCell::new(),
            file_operation_interest: OnceLock::new(),
            document_selectors: OnceLock::new(),
            config,
            req_timeout,
            root_path,
            root_uri,
            workspace_folders: Mutex::new(workspace_folders),
            initialize_notify: connection.initialized.clone(),
            shutdown_flushed: connection.shutdown_flushed,
        };

        Ok((client, connection.receiver))
    }

    /// Negotiate capabilities once and release requests queued during startup.
    pub async fn initialize(
        &self,
        enable_snippets: bool,
        client_info: lsp::ClientInfo,
    ) -> Result<()> {
        self.initialization
            .get_or_try_init(|| async {
                let response = self
                    .initialize_request(enable_snippets, client_info)
                    .await?;
                self.capabilities
                    .set(response.capabilities)
                    .expect("capabilities are installed by one initialization");
                self.notify::<lsp::notification::Initialized>(lsp::InitializedParams {});
                self.initialize_notify.notify_one();
                Ok::<_, Error>(())
            })
            .await?;
        Ok(())
    }

    async fn initialize_request(
        &self,
        enable_snippets: bool,
        client_info: lsp::ClientInfo,
    ) -> Result<lsp::InitializeResult> {
        #[allow(deprecated)]
        let params = lsp::InitializeParams {
            process_id: std::process::id().try_into().ok(),
            workspace_folders: Some(self.workspace_folders.lock().clone()),
            // root_path is obsolete, but some clients like pyright still use it so we specify both.
            // clients will prefer _uri if possible
            root_path: self.root_path.to_str().map(|path| path.to_owned()),
            root_uri: self.root_uri.clone(),
            initialization_options: self.config.clone(),
            capabilities: capabilities::advertised(enable_snippets),
            trace: None,
            client_info: Some(client_info),
            locale: None, // TODO
            work_done_progress_params: lsp::WorkDoneProgressParams::default(),
        };

        self.call::<lsp::request::Initialize>(params).await
    }

    /// Requests graceful shutdown without sending `exit`.
    pub async fn shutdown(&self) -> Result<()> {
        self.call::<lsp::request::Shutdown>(()).await
    }

    /// Queues the terminal LSP `exit` notification.
    pub fn exit(&self) {
        self.notify::<lsp::notification::Exit>(())
    }

    /// Sends the LSP shutdown request followed immediately by the exit
    /// notification, without waiting for the shutdown response (fire-and-forget).
    /// The server receives both in order and exits on its own; any late shutdown
    /// response is discarded. Quitting therefore never blocks on a slow server
    /// (e.g. gopls flushing ~1k log messages before it would answer `shutdown`).
    ///
    /// The child process is not waited on here: it is killed by `kill_on_drop`
    /// when this `Client` is dropped. `close_language_servers` first gives a short
    /// grace window so the `exit` reaches stdin and well-behaved servers can begin
    /// exiting before the kill.
    pub fn force_shutdown(&self) {
        let request = jsonrpc::MethodCall {
            jsonrpc: Some(jsonrpc::Version::V2),
            id: self.next_request_id(),
            method: <lsp::request::Shutdown as lsp::request::Request>::METHOD.to_string(),
            params: jsonrpc::Params::None,
        };
        let _ = self
            .pending_requests
            .send_fire_and_forget(&self.server_tx, request);
        self.exit();
    }

    /// Resolves once the `exit` notification has been written to the server's stdin
    /// (i.e. mitos's *outbound* write completed — independent of how slow the server
    /// is, since it doesn't wait for any server response).
    pub async fn wait_shutdown_flushed(&self) {
        self.shutdown_flushed.notified().await;
    }
}
