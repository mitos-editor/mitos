//! Saving through a link must preserve its identity and update the target.
use super::{assert_write, assert_write_quit_fails, helpers};
#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(not(unix))]
use std::os::windows::fs::symlink_file as symlink;

#[tokio::test(flavor = "multi_thread")]
async fn test_symlink_write() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = tempfile::NamedTempFile::new_in(&dir)?;
    let link = dir.path().join("linked");
    symlink(file.path(), &link)?;
    assert_write(&link, file.path()).await?;
    assert!(link.is_symlink());
    assert!(same_file::is_same_file(file.path(), &link)?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_symlink_write_relative() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let inner = dir.path().join("b");
    std::fs::create_dir(&inner)?;
    let file = tempfile::NamedTempFile::new_in(&inner)?;
    let link = dir.path().join("linked");
    let relative = file.path().strip_prefix(dir.path())?;
    symlink(relative, &link)?;
    assert_write(&link, file.path()).await?;
    assert_eq!(link.read_link()?, relative);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_symlink_write_fail() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = helpers::new_readonly_tempfile_in_dir(&dir)?;
    let link = dir.path().join("linked");
    symlink(file.path(), &link)?;
    assert_write_quit_fails(&link).await?;
    assert!(link.is_symlink());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(not(target_os = "android"))]
async fn test_hardlink_write() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = tempfile::NamedTempFile::new_in(&dir)?;
    let link = dir.path().join("linked");
    std::fs::hard_link(file.path(), &link)?;
    assert_write(&link, file.path()).await?;
    assert!(stdx::faccess::hardlink_count(&link)? > 1);
    assert!(same_file::is_same_file(file.path(), &link)?);
    Ok(())
}
