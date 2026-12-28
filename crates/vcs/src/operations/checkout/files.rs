//! Plan and validate checkout paths before installing files into the worktree.
use super::*;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

type Fingerprint = (gix::ObjectId, std::fs::Permissions);

pub(super) struct CheckoutFiles<'a> {
    root: &'a Path,
    hash: gix::hash::Kind,
    originals: BTreeMap<BString, Fingerprint>,
    replacements: Vec<PathBuf>,
}

impl<'a> CheckoutFiles<'a> {
    pub(super) fn plan(
        root: &'a Path,
        hash: gix::hash::Kind,
        changed: &BTreeSet<BString>,
        staged: &Entries,
        after: &Entries,
    ) -> Result<Self> {
        let mut originals = BTreeMap::new();
        let mut replacements = Vec::new();
        for path in changed {
            let relative = gix::path::from_bstr(path)?;
            if staged.contains_key(path) {
                originals.insert(path.clone(), fingerprint(&root.join(&relative), hash)?);
            }
            if after.contains_key(path) {
                replacements.push(relative.into_owned());
            }
        }
        let files = Self {
            root,
            hash,
            originals,
            replacements,
        };
        files.validate_destinations()?;
        Ok(files)
    }

    fn validate_destinations(&self) -> Result<()> {
        for relative in &self.replacements {
            validate_destination(self.root, relative, &self.originals)?;
        }
        Ok(())
    }

    pub(super) fn prepare(
        &self,
        repo: &gix::Repository,
        target: &mut gix::index::File,
        changed: &BTreeSet<BString>,
    ) -> Result<TempDir> {
        let scratch = tempfile::Builder::new()
            .prefix(".mitos-checkout-")
            .tempdir_in(self.root)?;
        let prepared = scratch.path().join("new");
        let backup = scratch.path().join("old");
        std::fs::create_dir(&prepared)?;
        std::fs::create_dir(&backup)?;
        // Keep all target .gitattributes entries so checkout uses the destination's filters.
        target.remove_entries(|_, path, _| {
            !changed.contains(path)
                && path.rsplit(|byte| *byte == b'/').next() != Some(b".gitattributes")
        });
        // Removing every unchanged entry leaves path storage in the index. Gix
        // cannot check out that empty entry list; refs and the index still need
        // to be committed below when switching between identical trees.
        if !target.entries().is_empty() {
            let mut options =
                repo.checkout_options(gix::worktree::stack::state::attributes::Source::IdMapping)?;
            options.destination_is_initially_empty = true;
            let outcome = gix::worktree::state::checkout(
                target,
                &prepared,
                repo.objects.clone().into_arc()?,
                &gix::progress::Discard,
                &gix::progress::Discard,
                &AtomicBool::new(false),
                options,
            )?;
            ensure!(
                outcome.errors.is_empty() && outcome.collisions.is_empty(),
                "Checkout reported errors or path collisions"
            );
        }

        // Filters may take time or run helpers. Recheck both the files to move
        // and their destinations while we can still abort without recovery.
        for (path, expected) in &self.originals {
            ensure!(
                &fingerprint(&self.root.join(gix::path::from_bstr(path)?), self.hash)? == expected,
                "Working-tree file changed during checkout preparation: {path}"
            );
        }
        self.validate_destinations()?;
        Ok(scratch)
    }

    /// Keep the originals until both the index and refs have been committed.
    pub(super) fn install(
        self,
        scratch: TempDir,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if let Err(error) = self.install_files(scratch.path()).and_then(|_| commit()) {
            let recovery = scratch.keep();
            bail!(
                "Checkout could not finish: {error}. Recovery files are saved at {}",
                recovery.display()
            );
        }
        Ok(())
    }

    fn install_files(&self, scratch: &Path) -> Result<()> {
        let backup = scratch.join("old");
        let prepared = scratch.join("new");
        for (path, expected) in &self.originals {
            let relative = gix::path::from_bstr(path)?;
            let destination = backup.join(&relative);
            std::fs::create_dir_all(destination.parent().unwrap())?;
            std::fs::rename(self.root.join(&relative), &destination)?;
            ensure!(
                &fingerprint(&destination, self.hash)? == expected,
                "Working-tree file changed during checkout: {path}"
            );
        }
        for relative in &self.replacements {
            let destination = self.root.join(relative);
            validate_destination(self.root, relative, &BTreeMap::new())?;
            if destination.is_dir() {
                remove_empty_directories(&destination)?;
            }
            std::fs::create_dir_all(destination.parent().unwrap())?;
            let source = prepared.join(relative);
            if std::fs::symlink_metadata(&source)?.is_symlink() {
                gix_fs::symlink::create(&std::fs::read_link(&source)?, &destination)?;
            } else {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)?;
                std::io::copy(&mut std::fs::File::open(&source)?, &mut file)?;
                file.set_permissions(std::fs::metadata(source)?.permissions())?;
            }
        }
        Ok(())
    }
}

fn validate_destination(
    root: &Path,
    relative: &Path,
    originals: &BTreeMap<BString, Fingerprint>,
) -> Result<()> {
    for ancestor in relative
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty())
    {
        let path = root.join(ancestor);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.is_dir() => {
                let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(ancestor)?);
                ensure!(
                    originals.contains_key(key.as_ref()),
                    "Checkout would overwrite an untracked or ignored path: {}",
                    path.display()
                );
            }
            Ok(_) if ancestor == relative => validate_directory_contents(root, &path, originals)?,
            Ok(_) => {}
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn validate_directory_contents(
    root: &Path,
    directory: &Path,
    originals: &BTreeMap<BString, Fingerprint>,
) -> Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            validate_directory_contents(root, &entry.path(), originals)?;
        } else {
            let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(
                entry.path().strip_prefix(root)?,
            )?)
            .into_owned();
            ensure!(
                originals.contains_key(&key),
                "Checkout would overwrite an untracked or ignored path: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

fn remove_empty_directories(directory: &Path) -> Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            remove_empty_directories(&entry.path())?;
        }
    }
    std::fs::remove_dir(directory)?;
    Ok(())
}

fn fingerprint(path: &Path, hash: gix::hash::Kind) -> Result<Fingerprint> {
    let metadata = std::fs::symlink_metadata(path)?;
    let bytes = if metadata.is_symlink() {
        gix::path::into_bstr(std::fs::read_link(path)?)?
            .into_owned()
            .into()
    } else {
        std::fs::read(path)?
    };
    Ok((
        gix::objs::compute_hash(hash, gix::objs::Kind::Blob, &bytes)?,
        metadata.permissions(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn prepared_files(root: &Path) -> Result<(CheckoutFiles<'_>, TempDir)> {
        let scratch = tempfile::tempdir_in(root)?;
        fs::create_dir(scratch.path().join("old"))?;
        fs::create_dir(scratch.path().join("new"))?;
        fs::write(scratch.path().join("index"), "original index")?;
        fs::write(root.join("untracked"), "keep")?;
        let hash = gix::hash::Kind::Sha1;
        let mut entries = Entries::new();
        for path in ["a", "b"] {
            fs::write(root.join(path), "original")?;
            fs::write(scratch.path().join("new").join(path), "replacement")?;
            entries.insert(
                path.into(),
                (gix::ObjectId::null(hash), gix::index::entry::Mode::FILE),
            );
        }
        let changed = entries.keys().cloned().collect();
        let files = CheckoutFiles::plan(root, hash, &changed, &entries, &entries)?;
        Ok((files, scratch))
    }

    #[test]
    fn edit_detected_after_first_move_remains_recoverable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let (files, scratch) = prepared_files(root)?;
        let recovery = scratch.path().to_owned();
        fs::write(root.join("a"), "last-minute edit")?;
        let error = files
            .install(scratch, || panic!("must not commit"))
            .unwrap_err();
        assert!(error.to_string().contains("changed during checkout: a"));
        assert!(error.to_string().contains(&recovery.display().to_string()));
        assert_eq!(
            fs::read_to_string(recovery.join("old/a"))?,
            "last-minute edit"
        );
        assert_eq!(
            fs::read_to_string(recovery.join("index"))?,
            "original index"
        );
        assert_eq!(fs::read_to_string(root.join("b"))?, "original");
        assert_eq!(fs::read_to_string(root.join("untracked"))?, "keep");
        Ok(())
    }

    #[test]
    fn failure_before_index_commit_keeps_originals_and_installed_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let (files, scratch) = prepared_files(root)?;
        let recovery = scratch.path().to_owned();
        let error = files
            .install(scratch, || bail!("index commit failed"))
            .unwrap_err();
        assert!(error.to_string().contains("index commit failed"));
        assert!(error.to_string().contains(&recovery.display().to_string()));
        for path in ["a", "b"] {
            assert_eq!(
                fs::read_to_string(recovery.join("old").join(path))?,
                "original"
            );
            assert_eq!(fs::read_to_string(root.join(path))?, "replacement");
        }
        assert_eq!(
            fs::read_to_string(recovery.join("index"))?,
            "original index"
        );
        assert_eq!(fs::read_to_string(root.join("untracked"))?, "keep");
        Ok(())
    }
}
