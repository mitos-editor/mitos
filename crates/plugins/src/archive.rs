//! Package declared files and validate releases before replacing installed packages.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context as _, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};

use serde::{Deserialize, Serialize};

use crate::{manifest, package_name, read_bounded, read_component, runtime, valid_identifier};

const RECEIPT: &str = ".mitos-install.json";

/// The public GitHub release that supplied an installed archive.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Release {
    pub repository: String,
    pub tag: String,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    release: Option<Release>,
    files: Vec<PathBuf>,
}

fn receipt(directory: &Path) -> Result<Option<Receipt>> {
    let path = directory.join(RECEIPT);
    if !path.try_exists()? {
        return Ok(None);
    }
    ensure!(path.symlink_metadata()?.is_file(), "invalid plugin receipt");
    Ok(Some(serde_json::from_slice(&read_bounded(
        &path,
        MAX_FILE_BYTES,
    )?)?))
}

/// Archives installed before Mitos recorded release information have no known source.
pub fn installed_release(root: &Path, id: &str) -> Result<Option<Release>> {
    ensure!(valid_identifier(id), "invalid plugin package name");
    Ok(receipt(&root.join(id))?.and_then(|receipt| receipt.release))
}

const MAX_FILES: usize = 512;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_PACKAGE_BYTES: u64 = 16 * MAX_FILE_BYTES;
const MAX_STREAM_BYTES: u64 = MAX_PACKAGE_BYTES + (MAX_FILES as u64 + 2) * 1024;

/// Use the source directory's name as the package ID and include its declared files.
/// Preserve any existing output archive.
pub fn build_archive(directory: &Path, output: &Path) -> Result<()> {
    let directory = directory
        .canonicalize()
        .with_context(|| format!("opening {}", directory.display()))?;
    let (package, files) = package_files(&directory)?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut archive = tar::Builder::new(GzEncoder::new(
        temporary.as_file_mut(),
        Compression::default(),
    ));
    let mut size = 0;
    for relative in files {
        let bytes = read_bounded(&directory.join(&relative), MAX_FILE_BYTES)?;
        size += bytes.len() as u64;
        ensure!(size <= MAX_PACKAGE_BYTES, "plugin package is too large");
        let archive_path = Path::new(&package.id).join(relative);
        let mut header = tar::Header::new_ustar();
        header.set_path(archive_path)?;
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        archive.append(&header, bytes.as_slice())?;
    }
    archive.into_inner()?.finish()?;
    temporary.persist_noclobber(output)?;
    Ok(())
}

/// Validate a release in a temporary directory before installing it.
/// Restore the previous package if moving the replacement into place fails.
pub fn install_archive(archive: &Path, root: &Path) -> Result<String> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    ensure!(
        file.metadata()?.len() <= MAX_STREAM_BYTES,
        "plugin archive is too large"
    );
    install(file, root, None, None, InstallMode::Replace)
}

#[derive(Debug, PartialEq, Eq)]
pub enum InstallMode {
    Replace,
    Missing,
    /// Only replace the release we saw before starting the download.
    Update(Release),
}

/// Install a downloaded release only if it contains the requested plugin.
pub fn install_release(
    reader: impl Read,
    root: &Path,
    expected: &str,
    release: Release,
    mode: InstallMode,
) -> Result<String> {
    install(reader, root, Some(expected), Some(release), mode)
}

fn lock(root: &Path, id: &str) -> Result<File> {
    let locks = root.join(".install-locks");
    fs::create_dir_all(&locks)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(id))?;
    lock.try_lock()
        .with_context(|| format!("another operation is updating '{id}'"))?;
    Ok(lock)
}

// Never remove unrelated files, even if a source checkout has a plugin.toml.
// Older installations have no receipt. Check their declared files without running setup.
fn check_destination(directory: &Path) -> Result<Option<Release>> {
    ensure!(
        directory.symlink_metadata()?.is_dir() && directory.join("plugin.toml").is_file(),
        "destination is not an installed plugin"
    );
    let (files, release) = match receipt(directory)? {
        Some(receipt) => (receipt.files, receipt.release),
        None => (declared_files(directory)?.1, None),
    };
    let mut actual = list_files(directory, 0)?;
    actual.retain(|file| file != Path::new(RECEIPT));
    ensure!(
        actual.iter().all(|file| files.contains(file)),
        "{} contains extra files; move them before continuing",
        directory.display()
    );
    Ok(release)
}

pub fn uninstall(root: &Path, id: &str) -> Result<()> {
    ensure!(valid_identifier(id), "invalid plugin package name");
    let _lock = lock(root, id)?;
    let directory = root.join(id);
    check_destination(&directory).with_context(|| format!("cannot uninstall '{id}'"))?;
    let staging = tempfile::Builder::new()
        .prefix(".plugin-remove-")
        .tempdir_in(root)?;
    fs::rename(directory, staging.path().join(id))?;
    staging.close()?;
    Ok(())
}

fn install(
    reader: impl Read,
    root: &Path,
    expected: Option<&str>,
    release: Option<Release>,
    mode: InstallMode,
) -> Result<String> {
    fs::create_dir_all(root)?;
    let staging = tempfile::Builder::new()
        .prefix(".plugin-stage-")
        .tempdir_in(root)?;
    let mut stream = reader.take(MAX_STREAM_BYTES + 1);
    let id = unpack(&mut stream, staging.path())?;
    io::copy(&mut stream, &mut io::sink())?;
    ensure!(stream.limit() > 0, "plugin archive is too large");
    if let Some(expected) = expected {
        ensure!(id == expected, "expected plugin '{expected}', found '{id}'");
    }
    let directory = staging.path().join(&id);
    let (_, files) = package_files(&directory)?;
    ensure!(
        list_files(&directory, 0)? == files,
        "plugin archive contains files outside its declared contributions"
    );

    // The receipt belongs to the installer. Archives cannot supply or override it.
    fs::write(
        directory.join(RECEIPT),
        serde_json::to_vec(&Receipt { release, files })?,
    )?;
    let _lock = lock(root, &id)?;
    let destination = root.join(&id);
    let backup = staging.path().join(".previous");
    match destination.symlink_metadata() {
        Ok(_) => {
            ensure!(mode != InstallMode::Missing, "plugin '{id}' already exists");
            let installed = check_destination(&destination)?;
            if let InstallMode::Update(previous) = mode {
                ensure!(
                    installed == Some(previous),
                    "plugin '{id}' changed during download, try again"
                );
            }
            fs::rename(&destination, &backup)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => ensure!(
            !matches!(mode, InstallMode::Update(_)),
            "plugin '{id}' was removed during download"
        ),
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = fs::rename(&directory, &destination) {
        if backup.exists() && fs::rename(&backup, &destination).is_err() {
            let backup = staging.keep().join(".previous");
            bail!(
                "install failed: {error}; previous package is in {}",
                backup.display()
            );
        }
        return Err(error.into());
    }
    Ok(id)
}

/// Extract only allowed regular files from a single package and enforce size limits.
fn unpack(file: impl Read, staging: &Path) -> Result<String> {
    let mut archive = tar::Archive::new(GzDecoder::new(file).take(MAX_STREAM_BYTES));
    let mut id = None::<String>;
    let mut size = 0;
    for (number, entry) in archive.entries()?.raw(true).enumerate() {
        let mut entry = entry?;
        ensure!(
            number < MAX_FILES && entry.size() <= MAX_FILE_BYTES,
            "plugin archive exceeds its limits"
        );
        size += entry.size();
        ensure!(
            size <= MAX_PACKAGE_BYTES,
            "plugin archive exceeds its size limit"
        );

        let path = entry.path_bytes();
        let path = std::str::from_utf8(&path)?;
        let (package, relative) = path
            .split_once('/')
            .context("expected a plugin directory in the archive")?;
        ensure!(
            valid_identifier(package)
                && allowed_path(relative)
                && entry.header().entry_type().is_file(),
            "unexpected plugin archive entry '{path}'"
        );
        let id = id.get_or_insert_with(|| package.to_owned());
        ensure!(
            id == package,
            "archive contains more than one plugin package"
        );
        let path = staging.join(package).join(relative);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut output =
            File::create_new(&path).with_context(|| format!("extracting {}", path.display()))?;
        io::copy(&mut entry, &mut output)?;
    }
    let mut stream = archive.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    ensure!(stream.limit() > 0, "plugin archive exceeds its size limit");
    id.context("plugin archive is empty")
}

/// Find the declared files and validate a component by running its setup.
fn package_files(directory: &Path) -> Result<(manifest::PackageManifest, Vec<PathBuf>)> {
    let (package, files) = declared_files(directory)?;
    if files.contains(&PathBuf::from("plugin.wasm")) {
        let bytes = read_component(&directory.join("plugin.wasm"))?;
        runtime::Runtime::compile(&runtime::engine()?, &bytes)
            .and_then(|component| runtime::Runtime::initialize(&component, &package.id))
            .with_context(|| format!("loading plugin '{}'", package.id))?;
    }
    Ok((package, files))
}

fn declared_files(directory: &Path) -> Result<(manifest::PackageManifest, Vec<PathBuf>)> {
    let id = package_name(directory)?;
    let package = manifest::read_package(directory, id)?.context("missing plugin.toml")?;
    let mut files = vec![PathBuf::from("plugin.toml")];
    let component = directory.join("plugin.wasm");
    if component.try_exists()? {
        files.push(PathBuf::from("plugin.wasm"));
    } else {
        ensure!(
            package.assets.is_some(),
            "expected plugin.wasm or an asset contribution"
        );
    }
    if let Some(assets) = &package.assets {
        if assets.themes {
            files.extend(
                list_files(&directory.join("themes"), 1)?
                    .into_iter()
                    .map(|path| Path::new("themes").join(path)),
            );
        }
        if assets.languages.is_some() {
            files.push(PathBuf::from("languages.toml"));
            let queries = directory.join("queries");
            if queries.exists() {
                files.extend(
                    list_files(&queries, 0)?
                        .into_iter()
                        .map(|path| Path::new("queries").join(path)),
                );
            }
        }
    }
    for path in &files {
        ensure!(
            path.iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()
                .is_some_and(|parts| allowed_path(&parts.join("/")))
                && directory.join(path).symlink_metadata()?.is_file(),
            "unexpected plugin file '{}'",
            path.display()
        );
    }
    ensure!(
        files.len() <= MAX_FILES,
        "plugin package contains too many files"
    );
    files.sort_unstable();
    Ok((package, files))
}

fn list_files(root: &Path, depth: usize) -> Result<Vec<PathBuf>> {
    ensure!(
        root.symlink_metadata()?.is_dir(),
        "expected a directory at {}",
        root.display()
    );
    let mut files = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = PathBuf::from(entry.file_name());
        if kind.is_dir() && depth < 2 {
            files.extend(
                list_files(&entry.path(), depth + 1)?
                    .into_iter()
                    .map(|path| name.join(path)),
            );
        } else {
            ensure!(
                kind.is_file(),
                "unexpected plugin file '{}'",
                entry.path().display()
            );
            files.push(name);
        }
        ensure!(
            files.len() <= MAX_FILES + 1,
            "plugin package contains too many files"
        );
    }
    files.sort_unstable();
    Ok(files)
}

fn allowed_path(relative: &str) -> bool {
    let file = |name: &str, extension: &str| {
        name.strip_suffix(extension).is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        })
    };
    match relative.split('/').collect::<Vec<_>>().as_slice() {
        ["plugin.toml" | "plugin.wasm" | "languages.toml"] => true,
        ["themes", name] => file(name, ".toml"),
        ["queries", language, name] => valid_identifier(language) && file(name, ".scm"),
        _ => false,
    }
}
