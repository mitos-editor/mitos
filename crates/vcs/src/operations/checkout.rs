//! Two-tree branch checkout: prepare filtered files before touching the worktree,
//! preserve unrelated index/worktree edits, and lock refs and index during installation.
use super::*;
use gix::{
    bstr::{BString, ByteSlice},
    refs::transaction::{PreviousValue, RefEdit},
};
use std::collections::{BTreeMap, BTreeSet};

mod files;
use files::CheckoutFiles;

type Entries = BTreeMap<BString, (gix::ObjectId, gix::index::entry::Mode)>;

fn entries(index: &gix::index::File) -> Entries {
    index
        .entries()
        .iter()
        .map(|entry| (entry.path(index).to_owned(), (entry.id, entry.mode)))
        .collect()
}

impl PreparedOperation {
    pub(super) fn switch_branch(&self, name: &str) -> Result<()> {
        self.checkout(name, None)?
            .into_applied()
            .context("Native branch checkout is unsupported")
    }

    /// Return Unsupported before mutation when Git must handle an unsupported index or submodule.
    pub(super) fn fast_forward(
        &self,
        name: &str,
        expected: Option<gix::ObjectId>,
        target: gix::ObjectId,
    ) -> Result<NativeOutcome> {
        self.checkout(name, Some((expected, target)))
    }

    fn checkout(
        &self,
        name: &str,
        fast_forward: Option<(Option<gix::ObjectId>, gix::ObjectId)>,
    ) -> Result<NativeOutcome> {
        let mut repo = self.repository.open_read(true)?;
        repo.committer_or_set_generic_fallback()?;
        let refname: gix::refs::FullName = format!("refs/heads/{name}").try_into()?;
        let head: gix::refs::Target = repo.find_reference("HEAD")?.target().into();
        let (target_tree, edits) = if let Some((expected, target)) = fast_forward {
            ensure!(
                head == gix::refs::Target::Symbolic(refname.clone())
                    && repository::current_head(&repo)? == expected
                    && repo.state().is_none(),
                "Git branch or HEAD changed during fetch; retry pull"
            );
            // Preserve Git's hook execution and signature verification until the native
            // checkout can provide those semantics as well.
            let config = repo.config_snapshot();
            if config.string("core.hooksPath").is_some()
                || config.boolean("merge.verifySignatures").unwrap_or(false)
                || ["post-merge", "reference-transaction"]
                    .iter()
                    .any(|name| repo.common_dir().join("hooks").join(name).exists())
            {
                return Ok(NativeOutcome::Unsupported(
                    "hooks or signature verification",
                ));
            }
            if let Some(current) = expected {
                let base = repo.merge_base(current, target)?.map(|id| id.detach());
                if base == Some(target) {
                    let index = repo.index_or_empty()?;
                    if !index::can_write(&repo, &index) {
                        return Ok(NativeOutcome::Unsupported("index format"));
                    }
                    self.ensure_current()?;
                    // Git records an undo point even when already up to date. Lock
                    // unchanged HEAD and its branch too, so a concurrent switch or
                    // ref update cannot publish an undo point for a different branch.
                    repo.edit_references([
                        RefEdit::update(
                            "HEAD".try_into()?,
                            head.clone(),
                            PreviousValue::MustExistAndMatch(head),
                            "",
                        ),
                        RefEdit::update(
                            refname,
                            current,
                            PreviousValue::MustExistAndMatch(current.into()),
                            "",
                        ),
                        RefEdit::update(
                            "ORIG_HEAD".try_into()?,
                            current,
                            PreviousValue::Any,
                            "pull: already up to date",
                        ),
                    ])?;
                    return Ok(NativeOutcome::Applied(()));
                }
                ensure!(
                    base == Some(current),
                    "Pull requires a fast-forward; branches have diverged"
                );
            }
            let message = "pull: fast-forward";
            // Dereferencing HEAD locks both HEAD and the branch, and writes both reflogs.
            let mut edits = vec![RefEdit::update(
                "HEAD".try_into()?,
                target,
                expected.map_or(PreviousValue::MustNotExist, |id| {
                    PreviousValue::MustExistAndMatch(id.into())
                }),
                message,
            )
            .with_deref(true)];
            if let Some(previous) = expected {
                edits.push(RefEdit::update(
                    "ORIG_HEAD".try_into()?,
                    previous,
                    PreviousValue::Any,
                    message,
                ));
            }
            (repo.find_commit(target)?.tree_id()?.detach(), edits)
        } else {
            if head == gix::refs::Target::Symbolic(refname.clone()) {
                return Ok(NativeOutcome::Applied(()));
            }
            branch::ensure_branch_unused(&repo, refname.as_ref())?;
            let mut branch = repo.find_reference(refname.as_ref())?;
            let target_ref: gix::refs::Target = branch.target().into();
            let tree = branch.peel_to_commit()?.tree_id()?.detach();
            let edits = vec![
                RefEdit::update(
                    "HEAD".try_into()?,
                    gix::refs::Target::Symbolic(refname.clone()),
                    PreviousValue::MustExistAndMatch(head),
                    format!("checkout: moving to {name}"),
                )
                .with_deref(false),
                RefEdit::update(
                    refname.clone(),
                    target_ref.clone(),
                    PreviousValue::MustExistAndMatch(target_ref),
                    "",
                )
                .with_deref(false),
            ];
            (tree, edits)
        };
        let mut target = repo.index_from_tree(&target_tree)?;
        let index_path = repo.index_path();
        let had_index = index_path.try_exists()?;
        let original = repo.index_or_empty()?;
        if fast_forward.is_some() && !index::can_write(&repo, &original) {
            return Ok(NativeOutcome::Unsupported("index format"));
        }
        ensure!(
            index::can_write(&repo, &original),
            "Resolve index conflicts or disable sparse checkout before switching branches"
        );
        let before = if repo.head()?.is_unborn() {
            Entries::new()
        } else {
            entries(&repo.index_from_tree(&repo.head_tree_id()?)?)
        };
        let staged = entries(&original);
        let after = entries(&target);
        let mut changed = BTreeSet::new();
        for path in before.keys().chain(staged.keys()).chain(after.keys()) {
            if before.get(path) == after.get(path) || staged.get(path) == after.get(path) {
                continue;
            }
            ensure!(
                staged.get(path) == before.get(path),
                "Checkout would overwrite staged changes at {path}"
            );
            for index in [&*original, &target] {
                if let Some(entry) = index.entry_by_path(path.as_bstr()) {
                    if fast_forward.is_some()
                        && (entry.mode.is_submodule()
                            || entry.flags.intersects(
                                gix::index::entry::Flags::ASSUME_VALID
                                    | gix::index::entry::Flags::SKIP_WORKTREE
                                    | gix::index::entry::Flags::INTENT_TO_ADD,
                            ))
                    {
                        return Ok(NativeOutcome::Unsupported("submodule or hidden entry"));
                    }
                    ensure!(
                        !entry.mode.is_submodule(),
                        "Switching a changed submodule requires a terminal checkout"
                    );
                    ensure!(
                        !entry.flags.intersects(
                            gix::index::entry::Flags::ASSUME_VALID
                                | gix::index::entry::Flags::SKIP_WORKTREE
                                | gix::index::entry::Flags::INTENT_TO_ADD
                        ),
                        "Checkout would affect an index entry with hidden changes at {path}"
                    );
                }
            }
            for component in path.split(|byte| *byte == b'/') {
                gix::validate::path::component(component.as_bstr(), None, Default::default())?;
            }
            changed.insert(path.clone());
        }
        // Compare worktree to index separately: staged changes on unaffected paths are allowed.
        for item in repo
            .status(gix::progress::Discard)?
            .untracked_files(gix::status::UntrackedFiles::None)
            .index_worktree_rewrites(None)
            .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
            .into_iter(None)?
        {
            let item = item?;
            if matches!(item, gix::status::Item::IndexWorktree(_)) {
                ensure!(
                    !changed
                        .iter()
                        .any(|path| overlaps(item.location(), path.as_bstr())),
                    "Checkout would overwrite working-tree changes at {}",
                    item.location()
                );
            }
        }
        let files = CheckoutFiles::plan(
            &self.repository.root,
            repo.object_hash(),
            &changed,
            &staged,
            &after,
        )?;
        self.ensure_current()?;
        let lock = gix::lock::File::acquire_to_update_resource(
            repo.index_path(),
            gix::lock::acquire::Fail::Immediately,
            None,
            repo.refs.shared_repository_permissions,
        )?;
        self.ensure_current()?;
        let fail = gix::lock::acquire::Fail::Immediately;
        let transaction = repo.refs.transaction().prepare(edits, fail, fail)?;
        if fast_forward.is_some() {
            // HEAD may have switched to another branch at the same commit before locking.
            ensure!(
                repo.head_name()?.as_ref() == Some(&refname),
                "Git branch changed during pull; retry pull"
            );
        } else {
            branch::ensure_branch_unused(&repo, refname.as_ref())?;
        }
        let scratch = files.prepare(&repo, &mut target, &changed)?;
        let mut next = (*original).clone();
        next.remove_entries(|_, path, _| changed.contains(path));
        for path in &changed {
            if let Some(entry) = target.entry_by_path(path.as_bstr()) {
                next.dangerously_push_entry(
                    Default::default(),
                    entry.id,
                    entry.flags,
                    entry.mode,
                    path.as_bstr(),
                );
            }
        }
        next.sort_entries();
        next.remove_tree();
        let mut output = std::io::BufWriter::new(lock);
        next.write_to(&mut output, Default::default())?;
        let lock = output.into_inner().map_err(|error| error.into_error())?;
        // Preserve originals until both index and HEAD have been committed. An I/O failure
        // retains this directory for recovery instead of discarding the saved files.
        if had_index {
            std::fs::copy(index_path, scratch.path().join("index"))
                .context("Failed to back up the index before checkout")?;
        } else {
            // The first checkout in an unborn repository may have no index yet.
            ensure!(!index_path.try_exists()?, "Index appeared during checkout");
        }
        let committer = repo.committer().transpose()?;

        // From the first worktree move onward, errors must never fall back to Git.
        files.install(scratch, || {
            lock.commit()?;
            transaction.commit(committer)?;
            Ok(())
        })?;
        Ok(NativeOutcome::Applied(()))
    }
}

fn overlaps(left: &gix::bstr::BStr, right: &gix::bstr::BStr) -> bool {
    left == right
        || left
            .strip_prefix(right.as_bytes())
            .is_some_and(|rest| rest.starts_with(b"/"))
        || right
            .strip_prefix(left.as_bytes())
            .is_some_and(|rest| rest.starts_with(b"/"))
}
