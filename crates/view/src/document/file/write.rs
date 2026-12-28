//! Keep the live path intact until a complete replacement is ready.

use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{self, Seek},
    path::Path,
};
use stdx::faccess::{copy_metadata, hardlink_count};
use tempfile::TempPath;
use tokio::fs::File;

pub(super) enum Write {
    Direct,
    // Preserve the inode shared with other names. Keep the backup even if the
    // future is dropped while the live file is being written.
    Linked(TempPath),
    Replace {
        staged: TempPath,
        original: Option<fs::Metadata>,
    },
}

impl Write {
    pub(super) fn prepare(path: &Path, atomic: bool) -> Result<(File, Self)> {
        let direct = || Ok((File::from_std(fs::File::create(path)?), Self::Direct));
        if !atomic {
            return direct();
        }
        let original = match fs::symlink_metadata(path) {
            Ok(meta) if !meta.is_file() => return direct(),
            Ok(meta) => Some(meta),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        let parent = path.parent().context("missing save directory")?;
        if original.is_some() && hardlink_count(path).ok() != Some(1) {
            let mut backup = tempfile::Builder::new()
                .suffix(".bck")
                .tempfile_in(parent)?;
            let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
            io::copy(&mut file, &mut backup)?;
            sync(backup.as_file())?;
            let mut backup = backup.into_temp_path();
            file.rewind()?;
            file.set_len(0)?;
            backup.disable_cleanup(true);
            return Ok((File::from_std(file), Self::Linked(backup)));
        }

        let mut builder = tempfile::Builder::new();
        builder.prefix(".mitos-");
        // New files should respect the same umask as File::create. Replacements
        // stay private until we can copy the original permissions.
        #[cfg(unix)]
        if original.is_none() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let (file, staged) = builder.tempfile_in(parent)?.into_parts();
        Ok((File::from_std(file), Self::Replace { staged, original }))
    }

    pub(super) fn finish(self, path: &Path, file: fs::File, encoded: Result<()>) -> Result<()> {
        match self {
            Self::Direct => {
                encoded?;
                sync(&file)?;
            }
            Self::Linked(backup) => {
                let result = encoded.and_then(|()| sync(&file).map_err(Into::into));
                if result.is_err() {
                    // Restore through the original handle in case another process
                    // has replaced this name since we opened the file.
                    restore(&backup, file).with_context(|| {
                        format!("could not restore backup {}", backup.display())
                    })?;
                }
                if let Err(error) = backup.close() {
                    log::warn!("Failed to remove save backup: {error}");
                }
                result?;
            }
            Self::Replace { staged, original } => {
                encoded?;
                if let Some(before) = &original {
                    let current = fs::symlink_metadata(path)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        ensure!(
                            (current.dev(), current.ino()) == (before.dev(), before.ino()),
                            "save destination replaced while writing"
                        );
                    }
                    ensure!(
                        current.is_file()
                            && current.len() == before.len()
                            && current.modified().ok() == before.modified().ok()
                            && hardlink_count(path)? == 1,
                        "save destination changed while writing"
                    );
                    copy_metadata(path, &staged)?;
                }
                sync(&file)?;
                drop(file);
                if original.is_some() {
                    staged.persist(path)?;
                } else {
                    staged.persist_noclobber(path)?;
                }
            }
        }
        Ok(())
    }
}

fn restore(backup: &Path, mut target: fs::File) -> io::Result<()> {
    let mut source = fs::File::open(backup)?;
    target.rewind()?;
    target.set_len(0)?;
    io::copy(&mut source, &mut target)?;
    sync(&target)
}

fn sync(file: &fs::File) -> io::Result<()> {
    // SMB on macOS can return either unsupported-operation code for fsync.
    match file.sync_all() {
        Err(err) if err.kind() == io::ErrorKind::Unsupported => Ok(()),
        #[allow(unreachable_patterns)]
        #[cfg(unix)]
        Err(err) if matches!(err.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP)) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[tokio::test]
    async fn staged_bytes_are_invisible_until_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("document");
        fs::write(&path, "original")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
        }
        for succeed in [false, true] {
            let (file, write) = Write::prepare(&path, true)?;
            assert_eq!(fs::read(&path)?, b"original");
            let mut file = file.into_std().await;
            file.write_all(b"replacement")?;
            assert_eq!(fs::read(&path)?, b"original");
            let result = write.finish(
                &path,
                file,
                succeed.then_some(()).context("encoding failed"),
            );
            assert_eq!(result.is_ok(), succeed);
            assert_eq!(
                fs::read_to_string(&path)?,
                if succeed { "replacement" } else { "original" }
            );
            assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path)?.permissions().mode() & 0o777, 0o640);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_metadata_copy_preserves_the_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("document");
        fs::write(&path, "original")?;
        let (file, write) = Write::prepare(&path, true)?;
        let Write::Replace { staged, .. } = &write else {
            panic!("expected staged replacement");
        };
        // Force copy_metadata to fail even under a privileged test runner.
        fs::remove_file(staged)?;
        let err = write
            .finish(&path, file.into_std().await, Ok(()))
            .unwrap_err();
        assert_eq!(
            err.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(fs::read(&path)?, b"original");
        Ok(())
    }

    #[tokio::test]
    async fn disabling_atomic_saves_writes_the_live_path_directly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("document");
        fs::write(&path, "original")?;
        let (file, write) = Write::prepare(&path, false)?;
        assert_eq!(fs::metadata(&path)?.len(), 0);
        let mut file = file.into_std().await;
        file.write_all(b"new")?;
        write.finish(&path, file, Ok(()))?;
        assert_eq!(fs::read(&path)?, b"new");
        Ok(())
    }

    #[tokio::test]
    async fn concurrent_changes_prevent_publication() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("document");
        for existing in [false, true] {
            if existing {
                fs::write(&path, "original")?;
            }
            let (file, write) = Write::prepare(&path, true)?;
            fs::write(&path, "external change")?;
            assert!(write.finish(&path, file.into_std().await, Ok(())).is_err());
            assert_eq!(fs::read(&path)?, b"external change");
        }
        Ok(())
    }

    #[tokio::test]
    async fn hard_links_share_successful_writes_and_rollback() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("original");
        let alias = dir.path().join("alias");
        fs::write(&path, "old")?;
        fs::hard_link(&path, &alias)?;
        for succeed in [false, true] {
            let (file, write) = Write::prepare(&path, true)?;
            let mut file = file.into_std().await;
            file.write_all(b"new")?;
            let result = write.finish(
                &path,
                file,
                succeed.then_some(()).context("encoding failed"),
            );
            assert_eq!(result.is_ok(), succeed);
            assert_eq!(fs::read(&alias)?, if succeed { b"new" } else { b"old" });
            assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        }
        Ok(())
    }
}
