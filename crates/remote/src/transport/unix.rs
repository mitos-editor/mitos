use anyhow::{ensure, Result};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::Path,
};
use tokio::net::{UnixListener, UnixStream};

// Socket mode bits aren't honored on every Unix. Check the directory on
// both ends before creating or trusting a socket in it.
pub(super) fn check_directory(directory: &Path) -> Result<()> {
    let metadata = directory.symlink_metadata()?;
    // SAFETY: geteuid takes no arguments and cannot fail.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0,
        "Mitos requires a private directory owned by the current user at {}",
        directory.display()
    );
    Ok(())
}

pub(super) struct Listener(UnixListener);

impl Listener {
    pub(super) fn bind(path: &Path) -> io::Result<Self> {
        // We hold the name lock, so a socket left here is from a previous run.
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.file_type().is_socket())
        {
            fs::remove_file(path)?;
        }
        UnixListener::bind(path).map(Self)
    }

    pub(super) async fn accept(&mut self) -> io::Result<UnixStream> {
        self.0.accept().await.map(|(stream, _)| stream)
    }
}

pub(super) async fn connect(path: &Path) -> Result<UnixStream> {
    check_directory(path.parent().unwrap())?;
    Ok(UnixStream::connect(path).await?)
}
