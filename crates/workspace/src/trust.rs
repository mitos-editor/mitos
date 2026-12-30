//! Workspace trust.
//!
//! Mitos can load workspace-local configuration (`.mitos/`) and launch language servers, both of
//! which can execute arbitrary code. By default these are gated behind explicit user trust granted
//! per-workspace.
//!
//! Trust is granted with `:workspace-trust` (or the popup) and revoked with `:workspace-untrust`.
//! A grant snapshots a hash of every file under `.mitos/`. If those files change later the
//! workspace becomes [`TrustStatus::Stale`] and local config is no longer loaded until the user
//! re-runs `:workspace-trust`. Language servers continue to launch under stale trust because the
//! binaries are configured globally and were not part of the changed surface.
//!
//! ## Storage
//!
//! Each trust entry is a small file at `<trust-store>/<sha256(workspace_path)>`. The
//! filename is the SHA-256 of the workspace's absolute path; the contents are a small
//! `key = value` block:
//!
//! ```text
//! path = /home/user/proj1
//! hash = sha256:abc123...
//! excluded = false
//! ```
//!
//! `hash` is omitted for excluded entries. The "one file per workspace" shape is safe under
//! multiple concurrent mitos instances writing trust for *different* workspaces (different
//! filenames). Two instances racing to trust the same workspace converge to identical content.
//!
//! ## Trusted globs (discouraged)
//!
//! `[editor.workspace-trust] trusted = [...]` is an escape hatch for users who keep many repos in a
//! predictable layout (`~/src/github.com/me/*`) and don't want to grant trust one workspace at a
//! time. A workspace whose path matches one of these globs is implicitly trusted for everything.
//!
//! This is deliberately weaker than an explicit `:workspace-trust` grant and is discouraged: it
//! bypasses the `.mitos/` hash pin (changes to local config are never re-checked) and it trusts any
//! repository that happens to land under a matching directory, including ones cloned there later. An
//! explicit exclude still wins over a matching glob.

use std::{
    collections::HashMap,
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use globset::{Glob, GlobSet, GlobSetBuilder};
use parking_lot::{Mutex, RwLock};
use sha2::{Digest, Sha256};

/// Checks whether a specific capability is trusted
#[derive(Debug, Clone, Copy)]
pub enum TrustQuery {
    /// Query language server permissions
    Lsp,
    /// Query debug adapter permissions
    Dap,
    /// Query whether `.mitos/` config can be loaded
    LocalConfig,
    /// Query whether git integration can trust the .git/config
    Git,
    /// Permission to run native tools requested by a plugin or build a local plugin.
    PluginProcess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustStatus {
    /// Workspace is trusted for the queried capability.
    Trusted,
    /// No trust decision has been made (and no implicit trust applies).
    Untrusted,
    /// Workspace was previously trusted, but the `.mitos/` tree has changed since the grant — the
    /// user should re-trust before local config is re-loaded. LSP launches may still proceed under
    /// stale trust because they use the (unchanged) globally-configured binaries.
    Stale,
    /// Workspace is on the exclude list. Never prompts again.
    Excluded,
}

impl TrustStatus {
    pub fn is_trusted(&self) -> bool {
        matches!(self, Self::Trusted)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImplicitTrustLevel {
    /// Prompt for every workspace.
    None,
    /// Mitos-launched server processes (LSP and DAP) start implicitly. Workspace-local config and
    /// git `Trust::Full` still require explicit trust.
    ///
    /// Default: language servers are how most people use the editor and the binaries are global
    /// (PATH-resolved, user-installed), so auto-launching them in a fresh workspace matches
    /// expectations.
    #[default]
    Servers,
    /// Everything is trusted unless the workspace is explicitly excluded.
    Insecure,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub level: ImplicitTrustLevel,
    /// Whether to surface the trust modal on `DocumentDidOpen` for untrusted workspaces.
    pub prompt: bool,
    /// Workspaces whose path matches one of these globs are implicitly trusted.
    pub trusted_globs: GlobSet,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            level: ImplicitTrustLevel::default(),
            prompt: true,
            trusted_globs: GlobSet::empty(),
        }
    }
}

/// Compile workspace-trust glob patterns into a matcher. `~` and environment variables are expanded
/// in each pattern; invalid patterns are logged and skipped rather than failing the whole config
/// load. Returns an empty set (matches nothing) when `patterns` is empty or all entries are invalid.
pub fn build_trusted_globs(patterns: &[String]) -> GlobSet {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let expanded = stdx::path::expand(pattern);
        match Glob::new(&expanded.to_string_lossy()) {
            Ok(glob) => {
                builder.add(glob);
            }
            Err(err) => log::error!("ignoring invalid workspace-trust glob {pattern:?}: {err}"),
        }
    }
    builder.build().unwrap_or_else(|err| {
        log::error!("failed to compile workspace-trust globs: {err}");
        GlobSet::empty()
    })
}

/// A completed configuration rewrite whose effect on a trust grant can be verified.
/// The caller supplies both file paths and the exact contents before and after rewriting.
pub struct ConfigMigration<'a> {
    pub target: &'a Path,
    pub backup: &'a Path,
    pub original: &'a str,
    pub updated: &'a str,
}

/// Runtime workspace-trust state. Cheap to clone (shared `Arc`).
#[derive(Clone)]
pub struct WorkspaceTrust {
    inner: Arc<Mutex<HashMap<PathBuf, CacheEntry>>>,
    config: Arc<RwLock<Config>>,
    store: PathBuf,
}

#[derive(Clone, Copy)]
struct CacheEntry {
    status: TrustStatus,
    /// Whether a supported workspace-local configuration file or a Jujutsu repository exists in
    /// the workspace at the time of the first uncached query. Snapshotted to keep [`WorkspaceTrust::workspace_restricted`]
    /// off the syscall path on repeat calls (statusline indicator runs per render).
    has_local_config: bool,
}

impl WorkspaceTrust {
    pub fn new(config: Config, store: PathBuf) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            config: Arc::new(RwLock::new(config)),
            store,
        }
    }

    /// A trust state that grants every capability, for callers that already know the workspace
    /// is trusted. CLI commands in arbitrary directories must use the configured trust policy.
    pub fn fully_trusted(store: PathBuf) -> Self {
        Self::new(
            Config {
                level: ImplicitTrustLevel::Insecure,
                ..Config::default()
            },
            store,
        )
    }

    pub fn implicit_level(&self) -> ImplicitTrustLevel {
        self.config.read().level
    }

    /// Whether the trust modal should be surfaced on `DocumentDidOpen`. When false the user is
    /// only informed via the statusline indicator and acts explicitly via `:workspace-trust`.
    pub fn prompts_enabled(&self) -> bool {
        self.config.read().prompt
    }

    /// Replace the configuration in-place. Clears the trust cache so the next query re-reads from
    /// disk. This catches external mutations to `.mitos/` that happened while mitos was running
    /// (the editor's in-memory cache would otherwise keep returning a stale `Trusted` even though
    /// `compute_workspace_hash` would now produce a different digest). Used by `:config-reload`.
    ///
    /// Session-only decisions made via [`Self::deny_once`] are discarded as part of the cache
    /// clear; the editor-owned prompt history suppresses re-prompting across the reload.
    pub fn set_config(&mut self, config: Config) {
        let mut current = self.config.write();
        *current = config;
        self.inner.lock().clear();
    }

    /// Raw on-disk trust status for `workspace`, ignoring implicit-trust-level shortcuts and the
    /// `demote_for_query` mapping. Use this when you need to distinguish *Stale* (was trusted,
    /// `.mitos/` changed) from *Untrusted* (never trusted)
    pub fn status(&self, workspace: &Path) -> TrustStatus {
        self.entry(workspace).status
    }

    /// Cache entry for `workspace`, loaded from disk on first call.
    fn entry(&self, workspace: &Path) -> CacheEntry {
        if let Some(entry) = self.inner.lock().get(workspace).copied() {
            return entry;
        }
        let status = load_status(&self.store, workspace);
        let has_local_config = has_local_config(workspace);
        let entry = CacheEntry {
            status,
            has_local_config,
        };
        self.inner.lock().insert(workspace.to_path_buf(), entry);
        entry
    }

    /// Query trust for `workspace` from the perspective of a specific subsystem.
    pub fn query(&self, workspace: &Path, query: TrustQuery) -> TrustStatus {
        let config = self.config.read();
        let raw = self.status(workspace);

        // Explicit excludes always win.
        if raw == TrustStatus::Excluded {
            return TrustStatus::Excluded;
        }

        // Implicit-trust shortcuts only apply once we've ruled out excludes.
        if config.level == ImplicitTrustLevel::Insecure {
            return TrustStatus::Trusted;
        }
        // A config-listed glob grants full implicit trust to the matching workspace.
        if config.trusted_globs.is_match(workspace) {
            return TrustStatus::Trusted;
        }
        if config.level == ImplicitTrustLevel::Servers
            && matches!(query, TrustQuery::Lsp | TrustQuery::Dap)
        {
            return TrustStatus::Trusted;
        }

        demote_for_query(raw, query)
    }

    /// Workspace-wide "is this workspace in restricted mode and would running `trust`
    /// change anything visible at the workspace level?" check.
    ///
    /// Reads the entire cache entry through `Self::entry` in a single lock acquisition (so the
    /// `Untrusted` branch's `has_local_config` snapshot is consistent with the status read). Cheap
    /// on the hot render path after the first query.
    pub fn workspace_restricted(&self, workspace: &Path) -> bool {
        let config = self.config.read();
        // If the workspace is fully trusted there's no restrictions.
        if config.level == ImplicitTrustLevel::Insecure || config.trusted_globs.is_match(workspace)
        {
            return false;
        }
        let entry = self.entry(workspace);
        match entry.status {
            TrustStatus::Stale => true,
            TrustStatus::Trusted | TrustStatus::Excluded => false,
            TrustStatus::Untrusted => entry.has_local_config,
        }
    }

    /// Per-document version of [`Self::workspace_restricted`].
    pub fn restricted_for_doc(&self, workspace: &Path, servers_to_load: bool) -> bool {
        if self.workspace_restricted(workspace) {
            return true;
        }
        if !servers_to_load {
            return false;
        }
        if self.status(workspace) != TrustStatus::Untrusted {
            return false;
        }
        !self.query(workspace, TrustQuery::Lsp).is_trusted()
            || !self.query(workspace, TrustQuery::Dap).is_trusted()
    }

    /// Persist trust with the current `.mitos/` hash before updating the cache.
    pub fn trust(&self, workspace: &Path) -> io::Result<()> {
        let hash = compute_workspace_hash(workspace);
        let has_local_config = has_local_config(workspace);
        write_entry(
            &self.store,
            workspace,
            &DiskEntry {
                hash,
                excluded: false,
            },
        )?;
        self.inner.lock().insert(
            workspace.to_path_buf(),
            CacheEntry {
                status: TrustStatus::Trusted,
                has_local_config,
            },
        );
        Ok(())
    }

    /// Preserve an existing grant only when known configuration rewrites and
    /// their new backups account for every change to the trusted fingerprint.
    /// Reconstruct the approved hash and the new hash from the same file reads;
    /// concurrent or unrelated edits must still make the workspace stale.
    pub fn record_config_migration(
        &self,
        workspace: &Path,
        migration: &ConfigMigration<'_>,
    ) -> bool {
        let Some(entry) = read_entry(&self.store, workspace).filter(|entry| !entry.excluded) else {
            return false;
        };
        let Some(approved_hash) = entry.hash else {
            return false;
        };
        let directory = workspace.join(".mitos");
        let mut files = Vec::new();
        walk(&directory, &mut files);
        files.sort();
        let mut previous = Sha256::new();
        let mut current = Sha256::new();
        let mut found_config = false;
        for file in files {
            let Ok(bytes) = fs::read(&file) else {
                return false;
            };
            let Ok(target) = fs::canonicalize(&file) else {
                return false;
            };
            let relative = file.strip_prefix(&directory).unwrap();
            let name = relative.to_string_lossy();
            hash_field(&mut current, name.as_bytes());
            hash_field(&mut current, &bytes);
            if target == migration.backup {
                if bytes != migration.original.as_bytes() {
                    return false;
                }
                continue;
            }
            hash_field(&mut previous, name.as_bytes());
            if target == migration.target {
                if bytes != migration.updated.as_bytes() {
                    return false;
                }
                found_config = true;
                hash_field(&mut previous, migration.original.as_bytes());
            } else {
                hash_field(&mut previous, &bytes);
            }
        }
        if !found_config || format!("sha256:{}", hex_encode(&previous.finalize())) != approved_hash
        {
            return false;
        }
        let entry = DiskEntry {
            hash: Some(format!("sha256:{}", hex_encode(&current.finalize()))),
            excluded: false,
        };
        if let Err(err) = write_entry(&self.store, workspace, &entry) {
            log::error!("{err}");
            return false;
        }
        self.inner.lock().remove(workspace);
        true
    }

    /// Re-read a workspace's trust grant after external configuration changes.
    pub fn invalidate(&self, workspace: &Path) {
        self.inner.lock().remove(workspace);
    }

    /// Revoke any persisted trust grant or exclusion for `workspace`.
    pub fn untrust(&self, workspace: &Path) -> io::Result<()> {
        remove_entry(&self.store, workspace)?;
        self.inner.lock().remove(workspace);
        Ok(())
    }

    /// Persist an exclusion before updating the cache — never prompts again.
    pub fn exclude(&self, workspace: &Path) -> io::Result<()> {
        let has_local_config = has_local_config(workspace);
        write_entry(
            &self.store,
            workspace,
            &DiskEntry {
                hash: None,
                excluded: true,
            },
        )?;
        self.inner.lock().insert(
            workspace.to_path_buf(),
            CacheEntry {
                status: TrustStatus::Excluded,
                has_local_config,
            },
        );
        Ok(())
    }

    /// Cache an untrusted decision for the current session.
    pub fn deny_once(&self, workspace: &Path) {
        let has_local_config = has_local_config(workspace);
        self.inner.lock().insert(
            workspace.to_path_buf(),
            CacheEntry {
                status: TrustStatus::Untrusted,
                has_local_config,
            },
        );
    }
}

fn has_local_config(workspace: &Path) -> bool {
    workspace.join(".mitos").join("config.toml").exists()
        || workspace.join(".mitos").join("languages.toml").exists()
        || workspace.join(".mitos").join("snippets.toml").exists()
        || std::fs::symlink_metadata(workspace.join(".mitos/snippets"))
            .is_ok_and(|metadata| metadata.is_dir())
        // Jujutsu has no reduced-trust mode: the repository is not read at all until trusted.
        || workspace.join(".jj").is_dir()
}

fn demote_for_query(status: TrustStatus, query: TrustQuery) -> TrustStatus {
    // Stale workspaces have their `.mitos/` config changed since trust was granted. LSP launches
    // still rely on globally-configured binaries that weren't part of the changed surface, so they
    // remain Trusted; other queries demote to Untrusted until the user re-trusts.
    match (status, query) {
        (TrustStatus::Stale, TrustQuery::Lsp) => TrustStatus::Trusted,
        (TrustStatus::Stale, _) => TrustStatus::Untrusted,
        _ => status,
    }
}

fn load_status(store: &Path, workspace: &Path) -> TrustStatus {
    match read_entry(store, workspace) {
        Some(entry) if entry.excluded => TrustStatus::Excluded,
        Some(entry) => {
            let current = compute_workspace_hash(workspace);
            if entry.hash == current {
                TrustStatus::Trusted
            } else {
                TrustStatus::Stale
            }
        }
        None => TrustStatus::Untrusted,
    }
}

// ---------- on-disk format ----------
//
// `<trust-store>/<sha256(canonical_workspace_path)>` is a small key-value file. The
// filename derives from the path, so concurrent mitos instances writing trust for *different*
// workspaces never touch the same file. The original path is stored inside as a sanity check and
// for `cat workspace_trust/*` debugging.

struct DiskEntry {
    hash: Option<String>,
    excluded: bool,
}

fn entry_path(store: &Path, workspace: &Path) -> PathBuf {
    store.join(path_filename(workspace))
}

fn path_filename(workspace: &Path) -> String {
    let mut hasher = Sha256::new();
    // `Path` is OsStr; encode lossy-but-deterministically. Two workspaces whose normalized paths
    // differ only in non-UTF-8 bytes will collide here, but workspace resolution returns paths derived
    // from CWD walking and that's already lossy on the FS side — accepting parity.
    hasher.update(workspace.as_os_str().to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    hex_encode(&digest)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn read_entry(store: &Path, workspace: &Path) -> Option<DiskEntry> {
    let path = entry_path(store, workspace);
    let contents = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            log::error!("workspace trust file {path:?} unreadable: {err:?}");
            return None;
        }
    };

    let mut stored_path: Option<String> = None;
    let mut hash: Option<String> = None;
    let mut excluded = false;
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        match k {
            "path" => stored_path = Some(v.to_string()),
            "hash" => hash = Some(v.to_string()),
            "excluded" => excluded = v == "true",
            _ => {}
        }
    }

    // Sanity check that we didn't hit a path collision: the path inside the file should match the
    // workspace we looked up.
    if let Some(stored) = stored_path
        && Path::new(&stored) != workspace
    {
        log::error!(
            "workspace trust file {path:?} contains path {stored:?}, expected {workspace:?}"
        );
        return None;
    }

    Some(DiskEntry { hash, excluded })
}

fn write_entry(store: &Path, workspace: &Path, entry: &DiskEntry) -> io::Result<()> {
    fs::create_dir_all(store).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "could not create workspace trust directory {}: {err}",
                store.display()
            ),
        )
    })?;
    let path = entry_path(store, workspace);

    let mut contents = String::new();
    let _ = writeln!(contents, "path = {}", workspace.display());
    if let Some(hash) = &entry.hash {
        let _ = writeln!(contents, "hash = {hash}");
    }
    let _ = writeln!(contents, "excluded = {}", entry.excluded);

    fs::write(&path, contents).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "could not write workspace trust file {}: {err}",
                path.display()
            ),
        )
    })
}

fn remove_entry(store: &Path, workspace: &Path) -> io::Result<()> {
    let path = entry_path(store, workspace);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io::Error::new(
            err.kind(),
            format!(
                "could not remove workspace trust file {}: {err}",
                path.display()
            ),
        )),
    }
}

// ---------- hashing ----------

/// SHA-256 of all files under `.mitos/`, used to detect changes to local config after trust was
/// granted. Returns `None` if `.mitos/` is absent or has no files, so a workspace with no local
/// config can still be trusted.
pub fn compute_workspace_hash(workspace: &Path) -> Option<String> {
    let mitos_dir = workspace.join(".mitos");
    if !mitos_dir.is_dir() {
        return None;
    }

    let mut files: Vec<PathBuf> = Vec::new();
    walk(&mitos_dir, &mut files);
    if files.is_empty() {
        return None;
    }
    files.sort();

    let mut hasher = Sha256::new();
    for file in &files {
        let rel = file.strip_prefix(&mitos_dir).unwrap_or(file);
        hash_field(&mut hasher, rel.to_string_lossy().as_bytes());
        match fs::read(file) {
            Ok(bytes) => hash_field(&mut hasher, &bytes),
            Err(err) => {
                log::warn!("workspace hash: treating unreadable file {file:?} as empty: {err:?}");
                hash_field(&mut hasher, &[]);
            }
        }
    }
    let digest = hasher.finalize();
    Some(format!("sha256:{}", hex_encode(&digest)))
}

/// Length-prefix a field before feeding it to the hasher.
fn hash_field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(direct) = entry.file_type() else {
            continue;
        };
        if direct.is_dir() {
            // Real directories only — don't follow symlinked directories to avoid filesystem
            // cycles via path-loop symlinks.
            walk(&path, out);
        } else if direct.is_file() {
            out.push(path);
        } else if direct.is_symlink() {
            // Symlinks to files (extremely common: dotfiles managers symlink `.mitos/config.toml`
            // to an external location). Follow once via `fs::metadata` which traverses links, then
            // include the file in the hash so mutations to the *target* are still detected.
            if let Ok(target) = fs::metadata(&path)
                && target.is_file()
            {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use std::io::Write;

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut f = fs::File::create(path).unwrap();
        f.write_all(contents.as_bytes()).unwrap();
    }

    #[test]
    fn persisted_decisions_are_scoped_to_the_supplied_store() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("project");
        fs::create_dir(&workspace).unwrap();
        let first_store = directory.path().join("first");
        let second_store = directory.path().join("second");
        let first = WorkspaceTrust::new(Config::default(), first_store.clone());
        first.trust(&workspace).unwrap();
        let restored = WorkspaceTrust::new(Config::default(), first_store);
        let independent = WorkspaceTrust::new(Config::default(), second_store);
        assert_eq!(restored.status(&workspace), TrustStatus::Trusted);
        assert_eq!(independent.status(&workspace), TrustStatus::Untrusted);
        restored.exclude(&workspace).unwrap();
        assert_eq!(restored.status(&workspace), TrustStatus::Excluded);
        assert_eq!(independent.status(&workspace), TrustStatus::Untrusted);
        let restarted = WorkspaceTrust::new(Config::default(), restored.store.clone());
        assert_eq!(restarted.status(&workspace), TrustStatus::Excluded);
        restored.deny_once(&workspace);
        assert_eq!(restored.status(&workspace), TrustStatus::Untrusted);
        assert_eq!(restarted.status(&workspace), TrustStatus::Excluded);
        restored.untrust(&workspace).unwrap();
        restored.untrust(&workspace).unwrap(); // Already absent is a successful revocation.
        restarted.invalidate(&workspace);
        assert_eq!(restarted.status(&workspace), TrustStatus::Untrusted);
    }

    #[test]
    fn failed_trust_preserves_the_cached_decision() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("project");
        let store = directory.path().join("trust-store");
        fs::write(&store, "not a directory").unwrap();
        let trust = WorkspaceTrust::new(Config::default(), store);
        trust.deny_once(&workspace);
        let error = trust.trust(&workspace).unwrap_err();
        assert!(error.to_string().contains("workspace trust directory"));
        assert_eq!(trust.status(&workspace), TrustStatus::Untrusted);
    }

    #[test]
    fn failed_exclusion_preserves_the_cached_decision() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("project");
        let store = directory.path().join("trust-store");
        let trust = WorkspaceTrust::new(Config::default(), store.clone());
        trust.trust(&workspace).unwrap();
        let entry = entry_path(&store, &workspace);
        fs::remove_file(&entry).unwrap();
        fs::create_dir(&entry).unwrap();
        let error = trust.exclude(&workspace).unwrap_err();
        assert!(error.to_string().contains(&entry.display().to_string()));
        assert_eq!(trust.status(&workspace), TrustStatus::Trusted);
    }

    #[test]
    fn failed_revocation_preserves_the_cached_decision() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("project");
        let store = directory.path().join("trust-store");
        let trust = WorkspaceTrust::new(Config::default(), store.clone());
        trust.trust(&workspace).unwrap();
        let entry = entry_path(&store, &workspace);
        fs::remove_file(&entry).unwrap();
        fs::create_dir(&entry).unwrap();
        let error = trust.untrust(&workspace).unwrap_err();
        assert!(error.to_string().contains(&entry.display().to_string()));
        assert_eq!(trust.status(&workspace), TrustStatus::Trusted);
    }

    #[test]
    fn untrusted_jujutsu_workspaces_are_restricted() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("project");
        fs::create_dir_all(workspace.join(".jj")).unwrap();
        let trust = WorkspaceTrust::new(Config::default(), directory.path().join("store"));
        assert!(trust.workspace_restricted(&workspace));
        trust.trust(&workspace).unwrap();
        assert!(!trust.workspace_restricted(&workspace));
    }

    #[test]
    fn hash_changes_when_mitos_dir_changes() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();

        let empty = compute_workspace_hash(workspace);
        assert_eq!(empty, None, ".mitos/ absent should hash to None");

        write_file(&workspace.join(".mitos").join("config.toml"), "a = 1");
        let h1 = compute_workspace_hash(workspace).expect("has files");
        assert!(h1.starts_with("sha256:"));

        // Same content → same hash
        let h1b = compute_workspace_hash(workspace).expect("has files");
        assert_eq!(h1, h1b);

        // Different content → different hash
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 2");
        let h2 = compute_workspace_hash(workspace).expect("has files");
        assert_ne!(h1, h2);

        // Added file → different hash
        write_file(&workspace.join(".mitos").join("languages.toml"), "");
        let h3 = compute_workspace_hash(workspace).expect("has files");
        assert_ne!(h2, h3);
    }

    #[test]
    fn sha256_known_vector() {
        // Cross-check sha2 crate against a well-known SHA-256 of "abc".
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            hex_encode(&h.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn workspace_restricted_hides_when_no_local_config() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();

        let trust = WorkspaceTrust::new(Config::default(), dir.path().join("trust-store"));
        // Untrusted + no .mitos/ → indicator should hide.
        assert!(!trust.workspace_restricted(workspace));

        // Untrusted + .mitos/config.toml exists → indicator should show.
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 1");
        // Bust the cache so the new file is picked up.
        trust.untrust(workspace).unwrap();
        assert!(trust.workspace_restricted(workspace));

        // After explicit trust, indicator hides.
        trust.trust(workspace).unwrap();
        assert!(!trust.workspace_restricted(workspace));

        // After mutation (and revoking the cached entry to simulate fresh load), workspace becomes
        // Stale → indicator should show again.
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 2");
        trust.inner.lock().remove(workspace);
        assert!(trust.workspace_restricted(workspace));
    }

    #[test]
    fn set_config_invalidates_cache_so_stale_is_detected() {
        // Regression: prior to this fix the editor's WorkspaceTrust cache held a `Trusted` entry
        // after `:workspace-trust` was run. If the user (or another process) modified `.mitos/`
        // while mitos was running, subsequent queries kept returning Trusted even though
        // `Config::load_default`'s transient WorkspaceTrust would correctly see Stale. Reloading
        // config now clears the cache so the editor sees the new state on the next query.
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 1");

        let mut trust = WorkspaceTrust::new(Config::default(), dir.path().join("trust-store"));
        trust.trust(workspace).unwrap();
        assert_eq!(trust.status(workspace), TrustStatus::Trusted);

        // External mutation while mitos is running.
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 2");

        // Without a refresh, the cache still says Trusted.
        assert_eq!(trust.status(workspace), TrustStatus::Trusted);

        // Simulate `:config-reload`.
        trust.set_config(Config::default());

        // Fresh disk read now detects the hash mismatch.
        assert_eq!(trust.status(workspace), TrustStatus::Stale);
    }

    #[cfg(unix)]
    #[test]
    fn hash_includes_symlinked_config_file() {
        // Regression: `.mitos/config.toml` is commonly a symlink to an external location (dotfiles
        // managers). The old `walk` only matched `is_dir() | is_file()`, so symlinks fell through
        // and were excluded from the hash entirely — trust was granted with an effectively empty
        // hash and config mutations went undetected.
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        let external = dir.path().join("external_config.toml");
        write_file(&external, "a = 1");

        fs::create_dir_all(workspace.join(".mitos")).unwrap();
        symlink(&external, workspace.join(".mitos").join("config.toml")).unwrap();

        let h1 = compute_workspace_hash(workspace).expect("symlink should be hashed");

        // Mutating the symlink *target* must change the hash.
        write_file(&external, "a = 2");
        let h2 = compute_workspace_hash(workspace).expect("symlink should be hashed");
        assert_ne!(
            h1, h2,
            "symlinked config file mutations must affect the hash"
        );
    }

    #[test]
    fn hash_distinguishes_file_split() {
        // Regression: without length-prefixing, two files
        //   foo.toml: "a"
        //   bar.toml: "b"
        // would feed the same byte stream to the hasher as a single file
        //   foo.toml: "a\0bar.toml\0b"
        // because the \0 separators were indistinguishable from content.
        let dir1 = tempfile::tempdir().unwrap();
        let split = dir1.path();
        write_file(&split.join(".mitos").join("foo.toml"), "a");
        write_file(&split.join(".mitos").join("bar.toml"), "b");

        let dir2 = tempfile::tempdir().unwrap();
        let merged = dir2.path();
        write_file(&merged.join(".mitos").join("foo.toml"), "a\0bar.toml\0b");

        let h1 = compute_workspace_hash(split).expect("split has files");
        let h2 = compute_workspace_hash(merged).expect("merged has files");
        assert_ne!(
            h1, h2,
            "length-prefixing must prevent file-vs-content ambiguity"
        );
    }

    #[test]
    fn level_insecure_does_not_bypass_excluded() {
        // Regression: under `level = "insecure"` an exclude entry on disk must still produce
        // `TrustStatus::Excluded` from `query()`. The old shortcut read only the in-memory cache,
        // so a cold cache silently returned `Trusted`.
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();

        // Seed an excluded entry via a level=None trust state.
        let bootstrap = WorkspaceTrust::new(Config::default(), dir.path().join("trust-store"));
        bootstrap.exclude(workspace).unwrap();

        // Fresh state (cold cache) under level=Insecure.
        let trust = WorkspaceTrust::new(
            Config {
                level: ImplicitTrustLevel::Insecure,
                ..Config::default()
            },
            dir.path().join("trust-store"),
        );
        assert_eq!(
            trust.query(workspace, TrustQuery::Lsp),
            TrustStatus::Excluded,
            "level=insecure must honor disk-persisted excludes even on a cold cache"
        );
        assert_eq!(
            trust.query(workspace, TrustQuery::LocalConfig),
            TrustStatus::Excluded
        );
    }

    #[test]
    fn trusted_glob_grants_full_trust_but_exclude_wins() {
        let dir = tempfile::tempdir().unwrap();
        let trusted = dir.path().join("trusted_proj");
        fs::create_dir_all(&trusted).unwrap();

        let pattern = format!("{}/*", dir.path().display());
        let trust = WorkspaceTrust::new(
            Config {
                level: ImplicitTrustLevel::None,
                trusted_globs: build_trusted_globs(&[pattern]),
                ..Config::default()
            },
            dir.path().join("trust-store"),
        );

        // Matching workspace is fully trusted for every capability, even local config (which
        // `level = "servers"` would still gate).
        assert_eq!(
            trust.query(&trusted, TrustQuery::LocalConfig),
            TrustStatus::Trusted
        );
        assert_eq!(trust.query(&trusted, TrustQuery::Git), TrustStatus::Trusted);
        assert!(!trust.workspace_restricted(&trusted));

        // A non-matching path (no `dir/*` segment match: it has a deeper component) still trusts
        // since `other` is directly under `dir`. Use a sibling outside `dir` to confirm no match.
        let outside = tempfile::tempdir().unwrap();
        assert_eq!(
            trust.query(outside.path(), TrustQuery::LocalConfig),
            TrustStatus::Untrusted
        );

        // Explicit excludes beat a matching glob.
        trust.exclude(&trusted).unwrap();
        assert_eq!(
            trust.query(&trusted, TrustQuery::LocalConfig),
            TrustStatus::Excluded
        );
        assert_eq!(
            trust.query(&trusted, TrustQuery::Lsp),
            TrustStatus::Excluded
        );
    }

    #[test]
    fn workspace_restricted_detects_stale() {
        // Regression: a previously-trusted workspace whose .mitos/ has since been modified must be
        // reported as restricted (so the indicator and stale-hint can fire). The old code piped
        // Stale through `demote_for_query` and matched Untrusted, which made the `Stale` arm of
        // `workspace_restricted` unreachable.
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 1");

        let trust = WorkspaceTrust::new(Config::default(), dir.path().join("trust-store"));
        trust.trust(workspace).unwrap();
        assert!(!trust.workspace_restricted(workspace));
        assert_eq!(trust.status(workspace), TrustStatus::Trusted);

        // Mutate `.mitos/` and bust the in-memory cache to force a re-read.
        write_file(&workspace.join(".mitos").join("config.toml"), "a = 2");
        trust.inner.lock().remove(workspace);

        assert_eq!(trust.status(workspace), TrustStatus::Stale);
        assert!(
            trust.workspace_restricted(workspace),
            "Stale workspace must light up the restricted indicator"
        );
    }

    #[test]
    fn path_filename_is_stable_and_path_specific() {
        let a = path_filename(Path::new("/home/u/proj1"));
        let b = path_filename(Path::new("/home/u/proj1"));
        let c = path_filename(Path::new("/home/u/proj2"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64); // hex sha256
    }
}
