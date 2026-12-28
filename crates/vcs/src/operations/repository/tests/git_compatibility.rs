//! Test Mitos with explicit expectations. Run the optional CLI comparisons
//! against a pinned Git in CI, or locally as described in CONTRIBUTING.md.
use super::*;

#[cfg(unix)]
fn write_hook(path: &Path, body: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

// The Rust test harness includes captured output in failure reports.
fn report_git_version() -> Result<()> {
    let output = std::process::Command::new("git")
        .arg("--version")
        .output()?;
    ensure!(output.status.success(), "git --version failed");
    eprint!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(())
}

#[cfg(unix)]
fn rejecting_hook(custom: bool) -> Result<(tempfile::TempDir, GitRepository, PathBuf)> {
    let dir = initial()?;
    let root = dir.path();
    exec_git_cmd(&["branch", "topic"], root);
    let hooks = root.join(if custom { "custom-hooks" } else { ".git/hooks" });
    std::fs::create_dir_all(&hooks)?;
    if custom {
        exec_git_cmd(&["config", "core.hooksPath", hooks.to_str().unwrap()], root);
    }
    write_hook(
        &hooks.join("reference-transaction"),
        "test \"$1\" != prepared",
    )?;
    let repo = GitRepository::discover(root)?;
    Ok((dir, repo, hooks))
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "Git CLI comparison, see CONTRIBUTING.md"]
async fn git_oracle_switch_rejects_reference_transaction() -> Result<()> {
    report_git_version()?;
    for custom in [false, true] {
        let (_dir, repo, _hooks) = rejecting_hook(custom)?;
        let switch = RepositoryOperation::SwitchBranch {
            name: "topic".into(),
        };
        assert!(execute(&repo, switch).await.is_err());
        assert_eq!(
            repo.open_read(true)?.head_name()?.unwrap().shorten(),
            "main"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn branch_actions_honor_reference_transaction_and_post_checkout_hooks() -> Result<()> {
    report_git_version()?;
    for custom in [false, true] {
        let (dir, repo, hooks) = rejecting_hook(custom)?;
        let root = dir.path();
        // Mitos delegates switches to Git. Whether the reference-transaction
        // hook runs on a symbolic HEAD update depends on that Git version.
        let switch = RepositoryOperation::SwitchBranch {
            name: "topic".into(),
        };
        assert!(switch.requires_git_hooks(&repo)?);
        for action in [
            RepositoryOperation::CreateBranch {
                name: "rejected".into(),
            },
            RepositoryOperation::DeleteBranch {
                name: "topic".into(),
            },
        ] {
            assert!(execute(&repo, action).await.is_err());
        }
        assert!(repo
            .open_read(true)?
            .try_find_reference("refs/heads/rejected")?
            .is_none());
        assert!(repo
            .open_read(true)?
            .try_find_reference("refs/heads/topic")?
            .is_some());
        assert_eq!(
            repo.open_read(true)?.head_name()?.unwrap().shorten(),
            "main"
        );
        std::fs::remove_file(hooks.join("reference-transaction"))?;
        write_hook(
            &hooks.join("post-checkout"),
            "printf '%s\\n' \"$3\" > \"$(git rev-parse --git-common-dir)/post-checkout-ran\"",
        )?;
        execute(&repo, switch).await?;
        assert_eq!(
            std::fs::read_to_string(root.join(".git/post-checkout-ran"))?,
            "1\n"
        );
        std::fs::remove_file(root.join(".git/post-checkout-ran"))?;
        let parent = tempfile::tempdir()?;
        let linked = parent.path().join("linked");
        execute(
            &repo,
            RepositoryOperation::CreateWorktree {
                path: linked.clone(),
                branch: Some("main".into()),
            },
        )
        .await?;
        assert_eq!(
            std::fs::read_to_string(linked.join("file.txt"))?,
            "initial\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".git/post-checkout-ran"))?,
            "1\n"
        );
    }
    Ok(())
}

fn fetch_fixture(source: &Path) -> tempfile::TempDir {
    let dir = empty_git_repo();
    let root = dir.path();
    exec_git_cmd(&["remote", "add", "origin", source.to_str().unwrap()], root);
    for key in [
        "fetch.prune",
        "fetch.pruneTags",
        "fetch.writeCommitGraph",
        "fetch.fsckObjects",
        "transfer.fsckObjects",
    ] {
        exec_git_cmd(&["config", key, "false"], root);
    }
    dir
}

fn native_fetch(repo: &GitRepository) -> Result<()> {
    ensure!(
        fetch::execute(repo, "origin", None)?
            .into_applied()
            .is_some(),
        "native fetch declined"
    );
    Ok(())
}

fn git_fetch(repo: &GitRepository) -> Result<()> {
    exec_git_cmd(&["fetch", "--no-recurse-submodules", "origin"], &repo.root);
    Ok(())
}

#[test]
fn native_fetch_custom_branch_refspecs() -> Result<()> {
    check_custom_branch_refspecs(native_fetch)
}

#[test]
#[ignore = "Git CLI comparison, see CONTRIBUTING.md"]
fn git_oracle_custom_branch_refspecs() -> Result<()> {
    check_custom_branch_refspecs(git_fetch)
}

fn check_custom_branch_refspecs(fetch: fn(&GitRepository) -> Result<()>) -> Result<()> {
    report_git_version()?;
    let source = initial()?;
    for name in ["other", "release/v1", "private/secret"] {
        exec_git_cmd(&["branch", name], source.path());
    }
    let id = gix::open(source.path())?.head_id()?.detach();
    // Configured mappings, local tracking names and FETCH_HEAD sources.
    // The upstream is fetched even without a mapping unless explicitly excluded.
    for (specs, tracking, sources) in [
        (
            vec!["refs/heads/main:refs/remotes/origin/trunk"],
            vec!["trunk"],
            vec!["main"],
        ),
        (
            vec!["+refs/heads/release/*:refs/remotes/origin/releases/*"],
            vec!["releases/v1"],
            vec!["main", "release/v1"],
        ),
        (
            vec!["+refs/heads/*:refs/remotes/origin/*", "^refs/heads/main"],
            vec!["other", "private/secret", "release/v1"],
            vec!["other", "private/secret", "release/v1"],
        ),
        (
            vec![
                "+refs/heads/main:refs/remotes/origin/trunk",
                "+refs/heads/release/*:refs/remotes/origin/releases/*",
            ],
            vec!["releases/v1", "trunk"],
            vec!["main", "release/v1"],
        ),
        (
            vec![
                "+refs/heads/*:refs/remotes/origin/*",
                "^refs/heads/private/*",
            ],
            vec!["HEAD", "main", "other", "release/v1"],
            vec!["main", "other", "release/v1"],
        ),
    ] {
        let dir = fetch_fixture(source.path());
        let root = dir.path();
        exec_git_cmd(&["config", "--unset-all", "remote.origin.fetch"], root);
        for spec in &specs {
            exec_git_cmd(&["config", "--add", "remote.origin.fetch", spec], root);
        }
        exec_git_cmd(&["config", "branch.main.remote", "origin"], root);
        exec_git_cmd(&["config", "branch.main.merge", "refs/heads/main"], root);
        let repo = GitRepository::discover(root)?;
        fetch(&repo).with_context(|| format!("{specs:?}"))?;
        let git = repo.open_read(true)?;
        let mut refs = Vec::new();
        for reference in git.references()?.all()? {
            let mut reference = reference?;
            if reference.name().as_bstr().starts_with(b"refs/remotes/") {
                refs.push(reference.name().as_bstr().to_str()?.to_owned());
                assert_eq!(reference.peel_to_id()?.detach(), id, "{specs:?}");
            }
        }
        refs.sort();
        let expected = tracking
            .iter()
            .map(|name| format!("refs/remotes/origin/{name}"))
            .collect::<Vec<_>>();
        assert_eq!(refs, expected, "{specs:?}");

        let contents = std::fs::read_to_string(git.git_dir().join("FETCH_HEAD"))?;
        let mut entries: Vec<_> = contents
            .lines()
            .map(|line| line.split_once(" of ").unwrap().0)
            .collect();
        entries.sort();
        let expected = sources
            .iter()
            .map(|name| {
                let marker = if *name == "main" { "" } else { "not-for-merge" };
                format!("{id}\t{marker}\tbranch '{name}'")
            })
            .collect::<Vec<_>>();
        assert_eq!(entries, expected, "{specs:?}");
        assert!(git.head()?.is_unborn());
        assert!(!root.join("file.txt").exists());
    }
    Ok(())
}

#[test]
fn native_fetch_records_default_head() -> Result<()> {
    check_remote_head(native_fetch)
}

#[test]
#[ignore = "Git CLI comparison, see CONTRIBUTING.md"]
fn git_oracle_remote_head() -> Result<()> {
    check_remote_head(git_fetch)
}

fn check_remote_head(fetch: fn(&GitRepository) -> Result<()>) -> Result<()> {
    report_git_version()?;
    for protocol in ["1", "2"] {
        for case in [
            "missing", "create", "never", "symbolic", "direct", "custom", "excluded", "detached",
            "unborn",
        ] {
            let source = initial()?;
            exec_git_cmd(&["branch", "other"], source.path());
            match case {
                "detached" => exec_git_cmd(&["checkout", "--detach"], source.path()),
                "unborn" => exec_git_cmd(
                    &["symbolic-ref", "HEAD", "refs/heads/missing"],
                    source.path(),
                ),
                _ => {}
            }
            let dir = fetch_fixture(source.path());
            let root = dir.path();
            exec_git_cmd(&["config", "protocol.version", protocol], root);
            match case {
                "create" | "never" => {
                    exec_git_cmd(&["config", "remote.origin.followRemoteHEAD", case], root)
                }
                "symbolic" => exec_git_cmd(
                    &[
                        "symbolic-ref",
                        "refs/remotes/origin/HEAD",
                        "refs/remotes/origin/other",
                    ],
                    root,
                ),
                "direct" => {
                    exec_git_cmd(&["fetch", "origin"], root);
                    let id = gix::open(source.path())?.head_id()?.to_string();
                    exec_git_cmd(
                        &["update-ref", "--no-deref", "refs/remotes/origin/HEAD", &id],
                        root,
                    );
                }
                "custom" => exec_git_cmd(
                    &[
                        "config",
                        "remote.origin.fetch",
                        "+refs/heads/*:refs/remotes/origin/branches/*",
                    ],
                    root,
                ),
                "excluded" => exec_git_cmd(
                    &["config", "--add", "remote.origin.fetch", "^refs/heads/main"],
                    root,
                ),
                _ => {}
            }
            let repository = GitRepository::discover(root)?;
            fetch(&repository).with_context(|| format!("{case} protocol {protocol}"))?;
            let git = repository.open_read(true)?;
            let head = git
                .try_find_reference("refs/remotes/origin/HEAD")?
                .map(|reference| reference.target().into_owned());
            // Only create a missing symbolic HEAD for an advertised, conventionally
            // tracked branch. Preserve either kind of existing reference.
            let expected = match case {
                "missing" | "create" => Some(gix::refs::Target::Symbolic(
                    "refs/remotes/origin/main".try_into()?,
                )),
                "symbolic" => Some(gix::refs::Target::Symbolic(
                    "refs/remotes/origin/other".try_into()?,
                )),
                "direct" => Some(gix::open(source.path())?.head_id()?.detach().into()),
                _ => None,
            };
            assert_eq!(head, expected, "{case} protocol {protocol}");
            // The advertised HEAD is inspection metadata and never an extra fetched entry.
            assert!(
                !std::fs::read_to_string(repository.git_dir.join("FETCH_HEAD"))?
                    .contains("ref 'HEAD'")
            );
            if matches!(case, "missing" | "create") {
                let remote = git.find_remote("origin")?;
                assert_eq!(
                    remote.default_branch()?.unwrap().as_bstr(),
                    b"refs/heads/main".as_bstr()
                );
            }
        }
    }
    Ok(())
}
