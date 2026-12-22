//! Small, plugin-owned values. Only the host chooses filesystem paths.

use crate::runtime::editor_bindings::StorageScope as Scope;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::PathBuf,
};

type Values = BTreeMap<String, String>;
const LIMIT: usize = 64 * 1024;
static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) struct Storage {
    directory: PathBuf,
    session: Values,
}

fn namespace(key: &str) -> String {
    use std::fmt::Write as _;
    let mut name = String::with_capacity(64);
    for byte in Sha256::digest(key) {
        write!(&mut name, "{byte:02x}").unwrap();
    }
    name
}

impl Storage {
    pub fn new(base: PathBuf, id: &str) -> Self {
        Self {
            directory: base.join(namespace(id)),
            session: Values::new(),
        }
    }

    fn path(&self, scope: Scope, workspace: Option<&str>) -> Result<Option<PathBuf>> {
        let name = match scope {
            Scope::Session => return Ok(None),
            Scope::User => "user.json".to_owned(),
            Scope::Workspace => format!("{}.json", namespace(workspace.context("no workspace")?)),
        };
        Ok(Some(self.directory.join(name)))
    }

    fn read(&self, path: Option<&PathBuf>) -> Result<Values> {
        let Some(path) = path else {
            return Ok(self.session.clone());
        };
        let file = match File::open(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Values::new()),
            other => other?,
        };
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT, "storage exceeds 64 KiB");
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn get(&self, scope: Scope, workspace: Option<&str>, key: &str) -> Result<Option<String>> {
        validate_key(key)?;
        Ok(self
            .read(self.path(scope, workspace)?.as_ref())?
            .remove(key))
    }

    pub fn set(
        &mut self,
        scope: Scope,
        workspace: Option<&str>,
        key: String,
        value: Option<String>,
    ) -> Result<()> {
        validate_key(&key)?;
        ensure!(
            value.as_ref().is_none_or(|value| value.len() <= LIMIT),
            "storage exceeds 64 KiB"
        );
        let path = self.path(scope, workspace)?;
        let _lock = WRITES.lock().unwrap_or_else(|error| error.into_inner());
        let mut values = self.read(path.as_ref())?;
        if let Some(value) = value {
            values.insert(key, value);
        } else if values.remove(&key).is_none() {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&values)?;
        ensure!(bytes.len() <= LIMIT, "storage exceeds 64 KiB");
        if let Some(path) = path {
            std::fs::create_dir_all(&self.directory)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
            file.write_all(&bytes)?;
            file.persist(path)?;
        } else {
            self.session = values;
        }
        Ok(())
    }
}

fn validate_key(key: &str) -> Result<()> {
    ensure!(
        (1..=128).contains(&key.len()) && !key.contains(char::is_control),
        "invalid storage key"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_are_private_and_writes_are_bounded() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let open = |id| Storage::new(dir.path().into(), id);
        let mut s = open("one");
        for scope in [Scope::User, Scope::Session, Scope::Workspace] {
            s.set(scope, Some("/a"), "../key".into(), Some("ok".into()))?;
            assert_eq!(s.get(scope, Some("/a"), "../key")?.as_deref(), Some("ok"));
            assert!(open("two").get(scope, Some("/a"), "../key")?.is_none());
            assert!(s
                .set(scope, Some("/a"), "../key".into(), Some("x".repeat(LIMIT)))
                .is_err());
        }
        let mut s = open("one");
        assert!(s.get(Scope::Workspace, Some("/b"), "../key")?.is_none());
        assert!(s.get(Scope::Session, None, "../key")?.is_none());
        assert_eq!(s.get(Scope::User, None, "../key")?.as_deref(), Some("ok"));
        assert_eq!(
            s.get(Scope::Workspace, Some("/a"), "../key")?.as_deref(),
            Some("ok")
        );
        s.set(Scope::User, None, "../key".into(), None)?;
        assert!(open("one").get(Scope::User, None, "../key")?.is_none());
        Ok(())
    }
}
