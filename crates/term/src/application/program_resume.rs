//! Report durable Mitos checkpoints using the OSC 7577 Program Resume Protocol.

use super::session::{Session, SessionStore};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{self, Instant, Interval, MissedTickBehavior};
use tui::backend::BackendExt;
use uuid::Uuid;
use view::Editor;

const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(2);
const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_REPORT_BYTES: usize = 2048;

pub(super) fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("program-resume").join("v1")
}

pub(super) struct ProgramResume {
    token: String,
    argv: String,
    store: SessionStore,
    saved: Option<(Session, Instant)>,
    reported_cwd: Option<PathBuf>,
    pub(super) timer: Interval,
}

impl ProgramResume {
    pub(super) fn new(
        token: OsString,
        state_dir: &Path,
        config: Option<&Path>,
    ) -> anyhow::Result<Option<Self>> {
        let Some(token) = token.into_string().ok().filter(|token| {
            (22..=64).contains(&token.len())
                && token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        }) else {
            return Ok(None);
        };
        let executable = std::env::current_exe()?;
        let Some(executable) = encode_absolute_path(&executable) else {
            return Ok(None);
        };
        let id = Uuid::new_v4();
        let mut argv = [
            executable,
            STANDARD.encode("--resume-session"),
            STANDARD.encode(id.to_string()),
        ]
        .join(",");
        if let Some(config) = config {
            let Some(config) = encode_absolute_path(config) else {
                return Ok(None);
            };
            write!(argv, ",{},{}", STANDARD.encode("--config"), config)?;
        }

        let directory = directory(state_dir);
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        prune(&directory);

        let mut timer =
            time::interval_at(Instant::now() + CHECKPOINT_INTERVAL, CHECKPOINT_INTERVAL);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Ok(Some(Self {
            token,
            argv,
            store: SessionStore::resume(&directory, id),
            saved: None,
            reported_cwd: None,
            timer,
        }))
    }

    pub(super) fn checkpoint(
        &mut self,
        editor: &Editor,
        backend: &mut impl BackendExt,
        force: bool,
    ) {
        let snapshot = self.store.capture(editor);
        if self
            .saved
            .as_ref()
            .is_none_or(|(saved, when)| saved != &snapshot || when.elapsed() >= REFRESH_INTERVAL)
        {
            if let Err(error) = self.store.write(&snapshot) {
                log::warn!("Could not checkpoint the terminal session: {error}");
                return;
            }
            self.saved = Some((snapshot, Instant::now()));
        }

        let cwd = std::env::current_dir().ok();
        if !force && self.reported_cwd.is_some() && self.reported_cwd == cwd {
            return;
        }
        let Some(cwd) = cwd else {
            self.clear_record(backend);
            return;
        };
        let Some(encoded) = encode_absolute_path(&cwd) else {
            self.clear_record(backend);
            return;
        };
        let fields = format!("argv={}:cwd={encoded}", self.argv);
        if let Some(report) = self.report(&fields) {
            if send(backend, &report) {
                self.reported_cwd = Some(cwd);
            }
        } else {
            self.clear_record(backend);
        }
    }

    pub(super) fn quit(mut self, backend: &mut impl BackendExt) {
        self.clear_record(backend);
        if let Err(error) = self.store.remove() {
            log::warn!("Could not remove the terminal checkpoint: {error}");
        }
    }

    fn clear_record(&mut self, backend: &mut impl BackendExt) {
        if self.reported_cwd.is_some()
            && let Some(report) = self.report("clear=1")
            && send(backend, &report)
        {
            self.reported_cwd = None;
        }
    }

    fn report(&self, fields: &str) -> Option<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        encode_report(std::process::id(), now, fields, &self.token)
    }
}

fn encode_absolute_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    (path.is_absolute() && !text.chars().any(char::is_control)).then(|| STANDARD.encode(text))
}

fn encode_report(pid: u32, time: u64, fields: &str, token: &str) -> Option<String> {
    if time == 0 {
        return None;
    }
    let body = format!("pid={pid}:time={time}:{fields}");
    let mut sha = Sha256::new();
    sha.update(body.as_bytes());
    sha.update(b":");
    sha.update(token.as_bytes());
    let mut report = format!("\x1b]7577;{body}:mac=");
    for byte in sha.finalize() {
        write!(report, "{byte:02x}").expect("writing to a String is infallible");
    }
    report.push_str("\x1b\\");
    (report.len() <= MAX_REPORT_BYTES).then_some(report)
}

fn send(backend: &mut impl BackendExt, report: &str) -> bool {
    match backend.write_control_sequence(report.as_bytes()) {
        Ok(()) => true,
        Err(error) => {
            log::debug!("Could not send terminal resume report: {error}");
            false
        }
    }
}

fn prune(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json")
            || path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| Uuid::parse_str(stem).ok())
                .is_none()
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        if entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= RETENTION)
            && let Err(error) = fs::remove_file(path)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::debug!("Could not remove an expired terminal checkpoint: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_protocol_clear_vector() {
        // Public example token and digest from the OSC 7577 specification.
        let report = encode_report(74877, 1795543200, "clear=1", "dummy-token-replace-me");
        assert_eq!(
            report.as_deref(),
            Some("\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\")
        );
    }

    #[test]
    fn reports_respect_wire_limits() {
        assert!(encode_report(1, 1, &"a".repeat(MAX_REPORT_BYTES), "token").is_none());
        assert!(encode_absolute_path(Path::new("relative")).is_none());
        let invalid = std::env::temp_dir().join("with\nnewline");
        assert!(encode_absolute_path(&invalid).is_none());
    }
}
