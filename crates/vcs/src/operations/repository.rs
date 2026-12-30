//! Branches, linked worktrees, and explicit remote operations.
//! Commands never invoke a shell and remote output is never exposed to callers.

use super::*;
use gix::bstr::ByteSlice;

#[derive(Clone, Debug)]
pub enum RepositoryOperation {
    CreateBranch {
        name: String,
    },
    DeleteBranch {
        name: String,
    },
    SwitchBranch {
        name: String,
    },
    CreateWorktree {
        path: PathBuf,
        branch: Option<String>,
    },
    RemoveWorktree {
        path: PathBuf,
    },
    LockWorktree {
        path: PathBuf,
    },
    UnlockWorktree {
        path: PathBuf,
    },
    Fetch {
        remote: Option<String>,
    },
    Pull {
        remote: Option<String>,
    },
    Push {
        remote: Option<String>,
    },
}

impl RepositoryOperation {
    /// Native ref and checkout APIs do not execute porcelain hooks. Decline
    /// before mutation so Git retains hook arguments, ordering and rejection.
    pub(super) fn requires_git_hooks(&self, repository: &GitRepository) -> Result<bool> {
        let hooks: &[&str] = match self {
            Self::CreateBranch { .. } | Self::DeleteBranch { .. } => &["reference-transaction"],
            Self::SwitchBranch { .. } | Self::CreateWorktree { .. } => {
                &["reference-transaction", "post-checkout"]
            }
            _ => return Ok(false),
        };
        let repo = repository.open_read(true)?;
        Ok(repo.config_snapshot().string("core.hooksPath").is_some()
            || hooks
                .iter()
                .any(|name| repo.common_dir().join("hooks").join(name).exists()))
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::CreateBranch { .. } => "Create branch",
            Self::DeleteBranch { .. } => "Delete merged branch",
            Self::SwitchBranch { .. } => "Switch branch",
            Self::CreateWorktree { .. } => "Create linked worktree",
            Self::RemoveWorktree { .. } => "Remove linked worktree",
            Self::LockWorktree { .. } => "Lock linked worktree",
            Self::UnlockWorktree { .. } => "Unlock linked worktree",
            Self::Fetch { .. } => "Fetch remote",
            Self::Pull { .. } => "Pull (fast-forward only)",
            Self::Push { .. } => "Push current branch",
        }
    }
    pub(super) fn changes_worktree(&self) -> bool {
        matches!(
            self,
            Self::SwitchBranch { .. }
                | Self::CreateWorktree { .. }
                | Self::RemoveWorktree { .. }
                | Self::Pull { .. }
        )
    }
    pub(super) fn affected_paths(&self, repo: &GitRepository) -> Vec<PathBuf> {
        match self {
            Self::CreateWorktree { path, .. } | Self::RemoveWorktree { path } => vec![path.clone()],
            Self::SwitchBranch { .. } | Self::Pull { .. } => vec![repo.root.clone()],
            _ => Vec::new(),
        }
    }

    pub(super) async fn execute(&self, repo: &GitRepository) -> Result<()> {
        let mut command = repo.command();
        match self {
            Self::CreateBranch { name } => {
                command.args(["branch", "--", name]);
            }
            Self::DeleteBranch { name } => {
                command.args(["branch", "--delete", "--", name]);
            }
            Self::SwitchBranch { name } => {
                command.args([
                    "switch",
                    "--no-guess",
                    "--no-recurse-submodules",
                    "--no-overwrite-ignore",
                    "--",
                    name,
                ]);
            }
            Self::CreateWorktree { path, branch } => {
                command.args(["worktree", "add"]);
                if branch.is_none() {
                    command.arg("--detach");
                }
                command
                    .arg("--")
                    .arg(path)
                    .arg(branch.as_deref().unwrap_or("HEAD"));
            }
            Self::RemoveWorktree { .. }
            | Self::LockWorktree { .. }
            | Self::UnlockWorktree { .. } => {
                unreachable!("branch and worktree mutations run in the native worker")
            }
            Self::Fetch { remote } => {
                let remote = remote.as_deref().context("Choose a remote first")?;
                let capture = repo.clone();
                let selected = remote.to_owned();
                if tokio::task::spawn_blocking(move || fetch::execute(&capture, &selected, None))
                    .await??
                    .into_applied()
                    .is_some()
                {
                    return Ok(());
                }
                command.args(["fetch", "--no-recurse-submodules", "--", remote]);
            }
            Self::Pull { remote } => {
                return pull(repo, remote.as_deref().context("Choose a remote first")?).await;
            }
            Self::Push { remote } => {
                let git = repo
                    .open(true)
                    .map_err(|_| anyhow::anyhow!("Could not read Git repository settings"))?;
                let (branch, destination) =
                    current_branch(&git, remote.as_deref().context("Choose a remote first")?)?;
                let remote = remote.as_deref().unwrap();
                let refspec = format!("refs/heads/{branch}:refs/heads/{destination}");
                // Git applies the configured mirror mode after parsing --no-mirror.
                let mirror_config = format!("remote.{remote}.mirror=false");
                command.args([
                    "-c",
                    &mirror_config,
                    "push",
                    "--no-force",
                    "--no-mirror",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    "--",
                    remote,
                    &refspec,
                ]);
            }
        }
        run_private(command, self.label()).await.map(|_| ())
    }
}

/// Fetch first, then fast-forward to an immutable commit without overwriting local files.
async fn pull(repo: &GitRepository, remote: &str) -> Result<()> {
    let capture = repo.clone();
    let selected = remote.to_owned();
    let (branch, destination, head) = tokio::task::spawn_blocking(move || {
        let git = capture
            .open(true)
            .map_err(|_| anyhow::anyhow!("Could not read Git repository settings"))?;
        let (branch, destination) = current_branch(&git, &selected)?;
        Ok::<_, anyhow::Error>((branch, destination, current_head(&git)?))
    })
    .await??;
    let capture = repo.clone();
    let selected = remote.to_owned();
    let requested = destination.clone();
    let fetched =
        tokio::task::spawn_blocking(move || fetch::execute(&capture, &selected, Some(&requested)))
            .await??
            .into_applied();
    let target = if let Some(fetched) = fetched {
        Some(
            fetched
                .target
                .context("Remote did not provide the requested branch")?,
        )
    } else {
        let mut fetch = repo.command();
        let reference = format!("refs/heads/{destination}");
        fetch.args(["fetch", "--no-recurse-submodules", "--", remote, &reference]);
        run_private(fetch, "Fetch for pull").await?;
        None
    };

    let validate = repo.clone();
    let remote_name = remote.to_owned();
    let target = tokio::task::spawn_blocking(move || {
        let git = validate
            .open_read(true)
            .map_err(|_| anyhow::anyhow!("Could not read Git repository settings"))?;
        let name = format!("refs/heads/{branch}");
        ensure!(
            git.head_name()?
                .as_ref()
                .is_some_and(|current| current.as_bstr() == name.as_bytes().as_bstr())
                && current_head(&git)? == head
                && git.state().is_none(),
            "Git branch or HEAD changed during fetch; retry pull"
        );
        let target = target.map_or_else(|| fetched_commit(&git), Ok)?;
        let prepared = validate.prepare_repository(
            RepositoryOperation::Pull {
                remote: Some(remote_name),
            },
            true,
        )?;
        let done = prepared
            .fast_forward(
                &branch,
                head,
                gix::ObjectId::from_hex(target.as_str().as_bytes())?,
            )?
            .into_applied()
            .is_some();
        Ok::<_, anyhow::Error>((target, done))
    })
    .await??;
    let (target, done) = target;
    if done {
        return Ok(());
    }

    let mut merge = repo.command();
    merge.args([
        "-c",
        "submodule.recurse=false",
        "-c",
        "merge.autoStash=false",
        "merge",
        "--ff-only",
        "--no-autostash",
        "--no-overwrite-ignore",
        "--",
        target.as_str(),
    ]);
    run_private(merge, "Pull (fast-forward only)")
        .await
        .map(|_| ())
}

// Resolve and peel once so checkout receives an immutable commit ID.
fn fetched_commit(repo: &gix::Repository) -> Result<history::RevisionId> {
    let id = repo
        .rev_parse_single("FETCH_HEAD^{commit}")
        .map_err(|_| anyhow::anyhow!("Could not read fetched commit; retry pull"))?;
    history::RevisionId::parse(&id.to_string())
}

pub(super) fn current_head(repo: &gix::Repository) -> Result<Option<gix::ObjectId>> {
    Ok(if repo.head()?.is_unborn() {
        None
    } else {
        Some(repo.head_id()?.detach())
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub upstream: String,
    pub divergence: Option<Divergence>,
}

/// Commits unique to this tip and to the repository's main branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    pub base: std::sync::Arc<str>,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub divergence: Option<Divergence>,
}

impl GitRepository {
    pub async fn branches(&self) -> Result<Vec<Branch>> {
        let mut cursor = Some(self.branch_cursor());
        let mut branches = Vec::new();
        while let Some(current) = cursor {
            let page = current.next_page().await?;
            branches.extend(page.branches.into_iter().map(|branch| (*branch).clone()));
            cursor = page.next;
        }
        branches.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(branches)
    }

    pub async fn worktrees(&self) -> Result<Vec<Worktree>> {
        let repository = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut repo = repository.open_read(false)?;
            repo.object_cache_size(Some(4 * 1024 * 1024));
            let mut comparison = divergence::Comparison::new(&repo);
            let main = repo.main_repo()?;
            let mut result = vec![Worktree {
                path: stdx::path::canonicalize_existing(
                    main.workdir().unwrap_or(main.common_dir()),
                ),
                branch: if main.is_bare() {
                    None
                } else {
                    local_head(&main)?
                },
                main: true,
                locked: false,
                prunable: false,
                divergence: current_head(&main)
                    .ok()
                    .flatten()
                    .and_then(|tip| comparison.as_mut()?.counts(&repo, tip)),
            }];
            let mut bytes = 0;
            for worktree in repo.worktrees()? {
                let path = stdx::path::canonicalize_existing(&worktree.base()?);
                bytes += path.as_os_str().as_encoded_bytes().len();
                ensure!(
                    bytes <= 1024 * 1024,
                    "Worktree listing exceeds the 1 MiB display limit"
                );
                let locked = worktree.is_locked();
                let prunable = !locked
                    && match std::fs::metadata(path.join(".git")) {
                        Ok(_) => false,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                        Err(error) => return Err(error.into()),
                    };
                let linked = worktree.into_repo_with_possibly_inaccessible_worktree()?;
                result.push(Worktree {
                    path,
                    branch: local_head(&linked)?,
                    main: false,
                    locked,
                    prunable,
                    divergence: current_head(&linked)
                        .ok()
                        .flatten()
                        .and_then(|tip| comparison.as_mut()?.counts(&repo, tip)),
                });
            }
            result[1..].sort_by(|a, b| a.path.cmp(&b.path));
            Ok(result)
        })
        .await?
    }

    pub fn prepare_repository(
        &self,
        mut operation: RepositoryOperation,
        trusted: bool,
    ) -> Result<PreparedOperation> {
        ensure!(
            trusted,
            "Git actions require workspace trust; run :workspace-trust first"
        );
        let repo = if matches!(
            operation,
            RepositoryOperation::CreateBranch { .. }
                | RepositoryOperation::DeleteBranch { .. }
                | RepositoryOperation::SwitchBranch { .. }
                | RepositoryOperation::CreateWorktree { .. }
                | RepositoryOperation::RemoveWorktree { .. }
                | RepositoryOperation::LockWorktree { .. }
                | RepositoryOperation::UnlockWorktree { .. }
        ) {
            self.open_read(true)
        } else {
            self.open(true)
        }
        .map_err(|_| anyhow::anyhow!("Could not read Git repository settings"))?;
        if !matches!(
            operation,
            RepositoryOperation::Fetch { .. } | RepositoryOperation::Push { .. }
        ) {
            ensure!(
                repo.state().is_none(),
                "Finish the current Git operation first"
            );
        }
        let mut watched = crate::repository::repository_watched_paths(&repo)?;
        match &mut operation {
            RepositoryOperation::CreateBranch { name }
            | RepositoryOperation::DeleteBranch { name }
            | RepositoryOperation::SwitchBranch { name } => {
                validate_branch(name)?;
                watched.push(self.common_dir.join("refs/heads").join(name));
            }
            RepositoryOperation::CreateWorktree { path, branch } => {
                *path = stdx::path::canonicalize_existing(path);
                ensure!(
                    std::fs::symlink_metadata(&*path).is_err(),
                    "The new worktree path already exists"
                );
                ensure!(
                    !path.starts_with(&self.root) && !self.root.starts_with(&*path),
                    "Create linked worktrees outside the current working tree"
                );
                ensure!(
                    !path.starts_with(&self.common_dir) && !path.starts_with(&self.git_dir),
                    "Create linked worktrees outside Git metadata"
                );
                if let Some(branch) = branch {
                    validate_branch(branch)?;
                    watched.push(self.common_dir.join("refs/heads").join(branch));
                }
                watched.push(path.clone());
            }
            RepositoryOperation::RemoveWorktree { path } => {
                *path = stdx::path::canonicalize_existing(path);
                ensure!(*path != self.root, "Cannot remove the current worktree");
                watched.extend([path.clone(), path.join(".git")]);
                let target = prepare_worktree_removal(&repo, path)?;
                let linked = target.repository()?;
                watched.extend([
                    linked.git_dir().join("HEAD"),
                    linked.git_dir().join("locked"),
                    linked.git_dir().join("gitdir"),
                    linked.git_dir().join("commondir"),
                ]);
            }
            RepositoryOperation::LockWorktree { path }
            | RepositoryOperation::UnlockWorktree { path } => {
                *path = stdx::path::canonicalize_existing(path);
                let main = repo.main_repo()?;
                ensure!(
                    main.workdir()
                        .is_none_or(|root| stdx::path::canonicalize_existing(root) != *path),
                    "The main worktree cannot be locked or unlocked"
                );
                let target = repo
                    .worktrees()?
                    .into_iter()
                    .find(|tree| {
                        tree.base()
                            .is_ok_and(|base| stdx::path::canonicalize_existing(&base) == *path)
                    })
                    .context("Choose a registered linked worktree")?;
                watched.extend([
                    target.git_dir().join("locked"),
                    target.git_dir().join("gitdir"),
                    target.git_dir().join("commondir"),
                ]);
            }
            RepositoryOperation::Fetch { remote }
            | RepositoryOperation::Pull { remote }
            | RepositoryOperation::Push { remote } => {
                let names = configured_remotes(&repo)?;
                let selected = match remote.take() {
                    Some(name) => {
                        ensure!(names.contains(&name), "Choose a configured remote name");
                        name
                    }
                    None => {
                        ensure!(
                            names.len() == 1,
                            "Choose a remote name: {}",
                            names.join(", ")
                        );
                        names[0].clone()
                    }
                };
                *remote = Some(selected);
            }
        }
        // Linked-worktree registrations and branch refs can change outside the editor.
        watched.extend([
            self.common_dir.join("worktrees"),
            self.common_dir.join("refs/heads"),
        ]);
        Ok(PreparedOperation {
            repository: self.clone(),
            expected: self.stamp(watched),
            operation: Operation::Repository(operation),
        })
    }
}

fn prepare_worktree_removal<'repo>(
    repo: &'repo gix::Repository,
    path: &Path,
) -> Result<gix::worktree::remove::Target<'repo>> {
    // Missing Windows paths cannot be canonicalized by gix to reconcile verbatim
    // and ordinary drive prefixes. Resolve the editor path to its registered form.
    let registered = repo
        .worktrees()?
        .into_iter()
        .filter_map(|tree| tree.base().ok())
        .find(|base| stdx::path::canonicalize_existing(base) == path)
        .context("Selected path is no longer a registered linked worktree")?;
    Ok(repo.prepare_remove_worktree(registered)?)
}

// Only read tracking names and refspecs. The high-level remote lookup filters
// repository-local remotes in reduced-trust workspaces, even for display.
fn upstream_name(repo: &gix::Repository, branch: &gix::refs::FullNameRef) -> Result<String> {
    upstream_reference(repo, branch)?
        .map(|name| Ok(name.shorten().to_str()?.to_owned()))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(super) fn upstream_reference(
    repo: &gix::Repository,
    branch: &gix::refs::FullNameRef,
) -> Result<Option<gix::refs::FullName>> {
    let config = repo.config_snapshot();
    let config = config.plumbing();
    let short = branch.shorten();
    let Some(remote) = config.string_by("branch", Some(short), "remote") else {
        return Ok(None);
    };
    let Some(merge) = config.string_by("branch", Some(short), "merge") else {
        return Ok(None);
    };
    let merge = gix::refs::FullName::try_from(merge)?;
    if remote == "." {
        return Ok(Some(merge));
    }
    let Some(specs) = config.strings_by("remote", Some(remote.as_ref()), "fetch") else {
        return Ok(None);
    };
    let specs = specs
        .iter()
        .map(|spec| gix::refspec::parse(spec.as_ref(), gix::refspec::parse::Operation::Fetch))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mappings = gix::refspec::MatchGroup::from_fetch_specs(specs).match_lhs(
        [gix::refspec::match_group::Item {
            full_ref_name: merge.as_bstr(),
            target: None,
            object: None,
        }]
        .into_iter(),
    );
    mappings
        .mappings
        .into_iter()
        .find_map(|mapping| mapping.rhs)
        .map(|name| gix::refs::FullName::try_from(name.into_owned()).map_err(Into::into))
        .transpose()
}

fn local_head(repo: &gix::Repository) -> Result<Option<String>> {
    repo.head_name()?
        .map(|name| {
            Ok(name
                .as_bstr()
                .to_str()?
                .strip_prefix("refs/heads/")
                .map(str::to_owned))
        })
        .transpose()
        .map(Option::flatten)
}

fn validate_branch(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.starts_with('-') && !name.contains("@{") && name != "HEAD",
        "Expected a branch name"
    );
    gix::refs::FullName::try_from(format!("refs/heads/{name}"))
        .map_err(|_| anyhow::anyhow!("Invalid branch name"))?;
    Ok(())
}

fn configured_remotes(repo: &gix::Repository) -> Result<Vec<String>> {
    let config = repo.config_snapshot();
    let mut names = config
        .plumbing()
        .sections_by_name("remote")
        .into_iter()
        .flatten()
        .filter_map(|section| section.header().subsection_name())
        .map(|name| {
            let name = name
                .to_str()
                .map_err(|_| anyhow::anyhow!("Remote name must be UTF-8"))?;
            ensure!(
                !name.is_empty()
                    && !name.starts_with('-')
                    && !name.chars().any(|c| c.is_control() || c.is_whitespace()),
                "Invalid remote name"
            );
            gix::refs::FullName::try_from(format!("refs/remotes/{name}/HEAD"))
                .map_err(|_| anyhow::anyhow!("Invalid remote name"))?;
            Ok(name.to_owned())
        })
        .collect::<Result<Vec<_>>>()?;
    names.sort();
    names.dedup();
    ensure!(!names.is_empty(), "No Git remotes configured");
    Ok(names)
}

fn current_branch(repo: &gix::Repository, remote: &str) -> Result<(String, String)> {
    let head = repo
        .head_name()?
        .context("Create or switch to a local branch first")?;
    let branch = head
        .as_bstr()
        .to_str()?
        .strip_prefix("refs/heads/")
        .context("Create or switch to a local branch first")?
        .to_owned();
    validate_branch(&branch)?;
    let config = repo.config_snapshot();
    let upstream_remote = config.string(&format!("branch.{branch}.remote"));
    let merge = config.string(&format!("branch.{branch}.merge"));
    let destination = if upstream_remote
        .as_ref()
        .map(|value| value.as_bstr())
        .is_some_and(|value| value == remote)
    {
        merge
            .as_ref()
            .map(|value| value.to_str())
            .transpose()?
            .and_then(|value| value.strip_prefix("refs/heads/"))
            .unwrap_or(&branch)
            .to_owned()
    } else {
        branch.clone()
    };
    validate_branch(&destination)?;
    Ok((branch, destination))
}

fn ensure_clean_worktree(path: &Path, owner: &GitRepository) -> Result<()> {
    let path = path.to_owned();
    let common_dir = owner.common_dir.clone();
    let repository = GitRepository::discover(&path)?;
    ensure!(
        repository.root == path && repository.common_dir == common_dir,
        "Selected path is no longer a linked worktree of this repository"
    );
    // Status needs Git for Windows' installed filter/line-ending defaults too.
    let mut repo = repository.open_read(false)?;
    // Keep the clean check read-only. Otherwise gix probes symlink support by
    // writing a temporary link, which changes the worktree directory stamp.
    let symlinks = repo
        .config_snapshot()
        .boolean("core.symlinks")
        .unwrap_or(true);
    let mut config = repo.config_snapshot_mut();
    config.append_config(
        [format!("core.symlinks={symlinks}")],
        gix::config::Source::Api,
    )?;
    config.commit()?;
    let index = repo.index_or_empty()?;
    let hidden = gix::index::entry::Flags::ASSUME_VALID | gix::index::entry::Flags::SKIP_WORKTREE;
    ensure!(!index.entries().iter().any(|entry| entry.flags.intersects(hidden)),
            "Worktree has assume-unchanged or skip-worktree index entries; inspect these files in Git before removing it");
    let mut status = repo
        .status(gix::progress::Discard)?
        .untracked_files(gix::status::UntrackedFiles::Files)
        .dirwalk_options(|options| {
            options.emit_ignored(Some(gix::dir::walk::EmissionMode::Matching))
        })
        .index_worktree_submodules(gix::status::Submodule::Given {
            ignore: gix::submodule::config::Ignore::None,
            check_dirty: true,
        })
        .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
        .into_iter(std::iter::empty::<gix::bstr::BString>())?;
    if let Some(change) = status.next() {
        change?;
        bail!("Worktree contains modified, untracked, or ignored files; clean it before removal");
    }
    Ok(())
}

/// Discard error output from Git, credential helpers, and hooks. It can contain remote URLs.
async fn run_private(mut command: Command, label: &'static str) -> Result<Vec<u8>> {
    let mut child = command
        .spawn()
        .context("Could not start Git; install git and ensure it is on PATH")?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (status, stdout, stderr) = tokio::join!(child.wait(), output(stdout), output(stderr));
    let status = status?;
    let (stdout, truncated) = stdout?;
    let _ = stderr?;
    ensure!(status.success(), "{label} failed ({status}). Check repository state and Git authentication in your terminal; command output is hidden because it can contain credentials");
    ensure!(!truncated, "Git listing exceeds the 1 MiB display limit");
    Ok(stdout)
}

#[cfg(test)]
mod tests;

mod branches;
mod divergence;
pub use branches::{BranchCursor, BranchPage, BRANCH_PAGE_SIZE};

impl PreparedOperation {
    pub(super) fn create_worktree(&self, path: &Path, branch: Option<&str>) -> Result<()> {
        let mut repo = self.repository.open_read(true)?;
        // add_worktree reopens the linked repository before writing its HEAD reflog.
        // Open-option fallbacks survive that reopen without changing a configured identity.
        repo.reload_with(|options| {
            options.config_overrides([
                "gitoxide.committer.nameFallback=no name configured",
                "gitoxide.committer.emailFallback=noEmailAvailable@example.com",
            ])
        })?;
        let repo = self.repository.verify_repository(repo)?;
        ensure!(
            std::fs::symlink_metadata(path).is_err(),
            "The new worktree path already exists"
        );
        let head = match branch {
            Some(name) => {
                let name: gix::refs::FullName = format!("refs/heads/{name}").try_into()?;
                super::branch::ensure_branch_unused(&repo, name.as_ref())?;
                gix::worktree::add::Head::Attached(name)
            }
            None => gix::worktree::add::Head::Detached(repo.head_commit()?.id),
        };
        self.ensure_current()?;
        let (_, outcome) = repo.add_worktree(
            path,
            head,
            gix::progress::Discard,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        ensure!(
            outcome.errors.is_empty() && outcome.collisions.is_empty(),
            "Worktree checkout reported errors or path collisions"
        );
        Ok(())
    }

    pub(super) fn remove_worktree(&self, path: &Path) -> Result<()> {
        let repo = self.repository.open_read(true)?;
        ensure!(
            stdx::path::canonicalize_existing(path) != self.repository.root,
            "Cannot remove the current worktree"
        );
        let target = prepare_worktree_removal(&repo, path)?;
        ensure!(
            stdx::path::canonicalize_existing(target.base()) == path,
            "Selected path is no longer a registered worktree"
        );
        match std::fs::symlink_metadata(path.join(".git")) {
            Ok(_) => {
                ensure_clean_worktree(path, &self.repository)?;
                self.ensure_current()?;
                target.remove(gix::worktree::remove::Force::Never, gix::progress::Discard)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let linked = target.repository()?;
                let git_dir = linked.git_dir();
                let _lock = gix::lock::File::acquire_to_update_resource(
                    git_dir.join("locked"),
                    gix::lock::acquire::Fail::Immediately,
                    None,
                    Default::default(),
                )?;
                ensure!(
                    !git_dir.join("locked").try_exists()?,
                    "Unlock the worktree before removing it"
                );
                ensure!(
                    std::fs::symlink_metadata(git_dir)?.file_type().is_dir(),
                    "Worktree registration is not a directory"
                );
                self.ensure_current()?;
                // An unavailable checkout may still contain files or be on an unmounted
                // drive. Only remove its selected registration, never the checkout path.
                std::fs::remove_dir_all(git_dir)?;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub(super) fn set_worktree_lock(&self, path: &Path, locked: bool) -> Result<()> {
        let repo = self.repository.open_read(true)?;
        let target = repo
            .worktrees()?
            .into_iter()
            .find(|tree| {
                tree.base()
                    .is_ok_and(|base| stdx::path::canonicalize_existing(&base) == path)
            })
            .context("Selected path is no longer a registered linked worktree")?;
        // Serialize native changes to the lock and reason, including from another editor.
        let _lock = gix::lock::File::acquire_to_update_resource(
            target.git_dir().join("locked"),
            gix::lock::acquire::Fail::Immediately,
            None,
            Default::default(),
        )?;
        self.ensure_current()?;
        // Re-locking preserves a reason supplied by Git or another tool.
        if locked && target.is_locked() {
            return Ok(());
        }
        target.set_lock(locked.then_some("".as_bytes().as_bstr()))?;
        Ok(())
    }
}
