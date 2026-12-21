//! Package declared files and validate releases before replacing installed packages.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context as _, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};

use crate::{manifest, package_name, read_bounded, read_component, runtime, valid_identifier};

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
    install(file, root, None)
}

/// Install a downloaded release only if it contains the requested plugin.
pub fn install_release(reader: impl Read, root: &Path, expected: &str) -> Result<String> {
    install(reader, root, Some(expected))
}

fn install(reader: impl Read, root: &Path, expected: Option<&str>) -> Result<String> {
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

    let locks = root.join(".install-locks");
    fs::create_dir_all(&locks)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(locks.join(&id))?;
    lock.try_lock()
        .with_context(|| format!("another install is updating '{id}'"))?;

    let destination = root.join(&id);
    let backup = staging.path().join(".previous");
    match destination.symlink_metadata() {
        Ok(metadata) => {
            ensure!(
                metadata.is_dir() && destination.join("plugin.toml").is_file(),
                "destination is not an installed plugin"
            );
            fs::rename(&destination, &backup)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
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
    let id = package_name(directory)?;
    let package = manifest::read_package(directory, id)?.context("missing plugin.toml")?;
    let mut files = vec![PathBuf::from("plugin.toml")];
    let component = directory.join("plugin.wasm");
    if component.try_exists()? {
        let bytes = read_component(&component)?;
        runtime::Runtime::compile(&runtime::engine()?, &bytes)
            .and_then(|component| runtime::Runtime::initialize(&component))
            .with_context(|| format!("loading plugin '{id}'"))?;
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
            files.len() <= MAX_FILES,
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
