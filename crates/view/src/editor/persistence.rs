//! Small, bounded editor state shared by multiple editor processes.

use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 512 * 1024;

pub(super) fn timestamp() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    nanos.try_into().unwrap_or(u64::MAX)
}

pub(super) struct StateFile {
    file: PathBuf,
}

impl StateFile {
    pub(super) fn new(directory: &Path, name: &str) -> Self {
        Self {
            file: directory.join(name),
        }
    }

    pub(super) fn load<T: Default + DeserializeOwned>(&self) -> anyhow::Result<T> {
        match File::open(&self.file) {
            Ok(file) => {
                anyhow::ensure!(
                    file.metadata()?.len() <= MAX_BYTES,
                    "editor state exceeds the size limit"
                );
                Ok(serde_json::from_reader(
                    BufReader::new(file).take(MAX_BYTES),
                )?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn merge<T: Default + DeserializeOwned + Serialize>(
        &self,
        merge: impl FnOnce(&mut T),
    ) -> anyhow::Result<()> {
        let directory = self
            .file
            .parent()
            .expect("state file has a parent directory");
        fs::create_dir_all(directory)?;
        // The lock has a stable inode across replacement of the data file.
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.file.with_extension("lock"))?;
        lock.lock()?;
        let mut state = self.load().unwrap_or_else(|error| {
            log::warn!("Could not read editor state {:?}: {error}", self.file);
            T::default()
        });
        merge(&mut state);
        let bytes = serde_json::to_vec(&state)?;
        anyhow::ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "editor state exceeds the size limit"
        );
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        io::Write::write_all(&mut temporary, &bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&self.file)?;
        Ok(())
    }
}
