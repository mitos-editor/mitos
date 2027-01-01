//! Small, bounded editor state shared by multiple editor processes.

use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{file_history::FileHistory, persistent_undo::UndoStore, Editor};

impl Editor {
    /// Supply storage once, before opening files. Hosts without a directory
    /// keep history in memory regardless of the user settings.
    pub fn set_history_directory(&mut self, directory: &Path) {
        assert!(
            self.history_directory.is_none(),
            "history storage already configured"
        );
        self.history_directory = Some(directory.to_owned());
        self.refresh_history(&self.config());
    }

    pub(super) fn refresh_history(&mut self, config: &editor_config::Config) {
        let Some(directory) = &self.history_directory else {
            return;
        };
        self.registers
            .configure_prompt_history(directory, config.history.clone());

        if config.files.history {
            self.file_history.get_or_insert_with(|| {
                // IDs increase on registration. An open buffer may still hold a
                // path, cursor or edit locations from the disabled interval.
                FileHistory::new(directory, self.documents.keys().copied().max())
            });
        } else if let Some(history) = self.file_history.take() {
            // Flush entries already captured, without sampling the current panes.
            history.flush();
        }

        if config.files.persistent_undo {
            if self.undo_store.is_none() {
                for doc in self.documents.values_mut() {
                    doc.buffer.start_undo_persistence();
                }
                self.undo_store = Some(UndoStore::new(directory));
            }
        } else {
            // A queued write already owns its snapshot. Later saves cannot
            // capture another one until a new recording interval begins.
            self.undo_store = None;
        }
    }
}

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
