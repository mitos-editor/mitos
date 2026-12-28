//! Native fetching for ordinary branch-tracking remotes.
//! Unsupported Git porcelain settings fall back before any network or ref writes.
use super::*;
use gix::bstr::{BString, ByteSlice};
use std::{io::Write, sync::atomic::AtomicBool};

pub(super) struct Outcome {
    pub target: Option<history::RevisionId>,
}

pub(super) fn execute(
    repository: &GitRepository,
    name: &str,
    branch: Option<&str>,
) -> Result<NativeOutcome<Outcome>> {
    // Transport and helper errors can contain credentials. Never expose their source chain.
    execute_inner(repository, name, branch).map_err(|_| anyhow::anyhow!(
        "Fetch failed. Check repository state and authentication in your terminal; remote output is hidden because it can contain credentials"
    ))
}

fn execute_inner(
    repository: &GitRepository,
    name: &str,
    branch: Option<&str>,
) -> Result<NativeOutcome<Outcome>> {
    let mut repo = repository.open(true)?;
    {
        let mut config = repo.config_snapshot_mut();
        config.append_config(
            [
                "gitoxide.credentials.terminalPrompt=false"
                    .as_bytes()
                    .as_bstr(),
                "gitoxide.credentials.helperStderr=false"
                    .as_bytes()
                    .as_bstr(),
            ],
            gix::config::Source::Api,
        )?;
        config.commit()?;
    }
    repo.committer_or_set_generic_fallback()?;
    let Plan {
        upstream,
        update_head,
        merge_sources,
    } = match prepare(&repo, &repository.root, name, branch)? {
        NativeOutcome::Unsupported(reason) => return Ok(NativeOutcome::Unsupported(reason)),
        NativeOutcome::Applied(plan) => plan,
    };

    // Keep FETCH_HEAD atomic, including in linked worktrees. gix updates tracking refs
    // under their own transactions but does not yet write FETCH_HEAD itself.
    let mut fetch_head = gix::lock::File::acquire_to_update_resource(
        repo.git_dir().join("FETCH_HEAD"),
        gix::lock::acquire::Fail::Immediately,
        None,
        Default::default(),
    )?;
    #[cfg(windows)]
    let connection = if upstream
        .url(gix::remote::Direction::Fetch)
        .is_some_and(|url| url.scheme == gix::url::Scheme::File)
    {
        // gix canonicalizes local repositories to extended Windows paths, which
        // its file transport cannot parse. Simplify after URL validation.
        let (mut url, version) =
            upstream.sanitized_url_and_version(gix::remote::Direction::Fetch)?;
        url.path =
            gix::path::into_bstr(dunce::simplified(&gix::path::from_bstr(&url.path)?).to_owned())?
                .into_owned();
        let transport = gix::protocol::transport::client::blocking_io::connect::connect(
            url,
            gix::protocol::transport::client::blocking_io::connect::Options {
                version,
                ..Default::default()
            },
        )?;
        upstream.to_connection_with_transport(transport)
    } else {
        upstream.connect(gix::remote::Direction::Fetch)?
    };
    #[cfg(not(windows))]
    let connection = upstream.connect(gix::remote::Direction::Fetch)?;
    let outcome = connection
        .prepare_fetch(
            gix::progress::Discard,
            gix::remote::ref_map::Options {
                // HEAD is outside the branch-derived prefix. Read its advertised
                // symref without adding a fetch mapping or a FETCH_HEAD entry for it.
                prefix_from_spec_as_filter_on_remote: !update_head,
                ..Default::default()
            },
        )?
        .receive(gix::progress::Discard, &AtomicBool::new(false))?;
    let target = write_fetch_head(
        &mut fetch_head,
        &repo,
        name,
        branch,
        &merge_sources,
        &outcome,
    )?;
    fetch_head.commit()?;
    if update_head {
        record_default_head(&repo, name, &outcome.ref_map)?;
    }
    Ok(NativeOutcome::Applied(Outcome { target }))
}

struct Plan<'repo> {
    upstream: gix::Remote<'repo>,
    update_head: bool,
    merge_sources: Vec<BString>,
}

/// This is the last point where falling back to Git is safe. Once the remote
/// has been contacted, a failure must never trigger a second fetch.
fn prepare<'repo>(
    repo: &'repo gix::Repository,
    root: &Path,
    name: &str,
    branch: Option<&str>,
) -> Result<NativeOutcome<Plan<'repo>>> {
    let config = repo.config_snapshot();
    // gix currently has no pruning or partial-clone fetch implementation.
    for key in [
        "fetch.prune".to_owned(),
        "fetch.pruneTags".into(),
        "fetch.fsckObjects".into(),
        "transfer.fsckObjects".into(),
        "fetch.writeCommitGraph".into(),
        format!("remote.{name}.prune"),
        format!("remote.{name}.pruneTags"),
        format!("remote.{name}.mirror"),
        format!("remote.{name}.promisor"),
    ] {
        if config.plumbing().boolean(key.as_str())?.unwrap_or(false) {
            return Ok(NativeOutcome::Unsupported("fetch configuration"));
        }
    }
    if [
        "extensions.partialClone".to_owned(),
        format!("remote.{name}.partialCloneFilter"),
        format!("remote.{name}.uploadpack"),
    ]
    .iter()
    .any(|key| config.string(key.as_str()).is_some())
    {
        return Ok(NativeOutcome::Unsupported("fetch configuration"));
    }
    let follow_head = config.string(format!("remote.{name}.followRemoteHEAD").as_str());
    // Git's default `create` preserves an existing HEAD. Modes which
    // replace it or emit transition warnings remain with Git before any writes.
    if follow_head.as_ref().is_some_and(|value| {
        !value.eq_ignore_ascii_case(b"create") && !value.eq_ignore_ascii_case(b"never")
    }) {
        return Ok(NativeOutcome::Unsupported("remote HEAD policy"));
    }
    let update_head = branch.is_none()
        && !follow_head
            .as_ref()
            .is_some_and(|value| value.eq_ignore_ascii_case(b"never"))
        // An existing HEAD is preserved, so retain remote prefix filtering on
        // subsequent fetches instead of enumerating unrelated namespaces.
        && repo.try_find_reference(format!("refs/remotes/{name}/HEAD").as_str())?.is_none();
    let mut upstream = repo.find_remote(name.as_bytes().as_bstr())?;
    let mut url = upstream
        .url(gix::remote::Direction::Fetch)
        .context("Remote has no fetch URL")?
        .clone();
    // gix's SSH transport forwards helper stderr directly. Keep private remote
    // output and configured askpass behavior with Git until these are controllable.
    if matches!(url.scheme, gix::url::Scheme::Ext | gix::url::Scheme::Ssh)
        || config.string("core.askPass").is_some()
        || std::env::var_os("GIT_ASKPASS").is_some()
        || std::env::var_os("SSH_ASKPASS").is_some()
    {
        return Ok(NativeOutcome::Unsupported("transport or authentication"));
    }
    if url.scheme == gix::url::Scheme::File {
        let path = gix::path::from_bstr(&url.path)?;
        if !path.is_absolute() {
            url.path = gix::path::into_bstr(root.join(path))?.into_owned();
            upstream = upstream.with_url_without_url_rewrite(url)?;
        }
    }
    let specs = upstream.refspecs(gix::remote::Direction::Fetch);
    use gix::refspec::{instruction::Fetch, Instruction};
    let destination = format!("refs/remotes/{name}/");
    let mut has_mapping = false;
    for spec in specs {
        match spec.to_ref().instruction() {
            Instruction::Fetch(Fetch::AndUpdate { src, dst, .. })
                if src.starts_with(b"refs/heads/") && dst.starts_with(destination.as_bytes()) =>
            {
                has_mapping = true;
            }
            Instruction::Fetch(Fetch::Exclude { src }) if src.starts_with(b"refs/heads/") => {}
            _ => return Ok(NativeOutcome::Unsupported("fetch refspecs")),
        }
    }
    if !has_mapping {
        return Ok(NativeOutcome::Unsupported("fetch refspecs"));
    }
    let (merge_sources, selected) = if let Some(branch) = branch {
        let source = BString::from(format!("refs/heads/{branch}"));
        let Some(selected) = pull_refspecs(specs, source.as_bstr())? else {
            return Ok(NativeOutcome::Unsupported("fetch refspecs"));
        };
        (vec![source], selected)
    } else {
        let merge = configured_merge_sources(repo, name)?;
        if merge.iter().any(|name| !name.starts_with(b"refs/heads/")) {
            return Ok(NativeOutcome::Unsupported("upstream refspec"));
        }
        // Request unmapped upstreams without creating a tracking ref. Keep
        // them in the same group so configured exclusions still apply.
        let selected = if merge.is_empty() {
            Vec::new()
        } else {
            specs
                .iter()
                .map(|spec| spec.to_ref().to_bstring())
                .chain(merge.iter().cloned())
                .collect()
        };
        (merge, selected)
    };
    if !selected.is_empty() {
        upstream.replace_refspecs(
            selected.iter().map(|spec| spec.as_bstr()),
            gix::remote::Direction::Fetch,
        )?;
    }
    Ok(NativeOutcome::Applied(Plan {
        upstream,
        update_head,
        merge_sources,
    }))
}

fn configured_merge_sources(repo: &gix::Repository, name: &str) -> Result<Vec<BString>> {
    let Some(head) = repo.head_name()? else {
        return Ok(Vec::new());
    };
    let config = repo.config_snapshot();
    let key = format!("branch.{}", head.shorten());
    if !config
        .string(format!("{key}.remote").as_str())
        .is_some_and(|remote| remote.as_bstr() == name)
    {
        return Ok(Vec::new());
    }
    Ok(config
        .plumbing()
        .strings(format!("{key}.merge").as_str())
        .unwrap_or_default()
        .into_iter()
        .collect())
}

/// Validate the received ref updates and write the locked file. The caller
/// commits it only after every entry and the requested pull target are valid.
fn write_fetch_head(
    file: &mut impl Write,
    repo: &gix::Repository,
    name: &str,
    branch: Option<&str>,
    merge_sources: &[BString],
    outcome: &gix::remote::fetch::Outcome,
) -> Result<Option<history::RevisionId>> {
    use gix::remote::fetch::{refs::update::Mode, Status};
    let updates = match &outcome.status {
        Status::Change { update_refs, .. } | Status::NoPackReceived { update_refs, .. } => {
            update_refs
        }
    };
    ensure!(
        updates.updates.iter().all(|update| matches!(
            update.mode,
            Mode::NoChangeNeeded
                | Mode::FastForward
                | Mode::Forced
                | Mode::New
                | Mode::ImplicitTagNotSentByRemote
        )),
        "Remote rejected a reference update"
    );
    // One entry per source, with merge candidates first in ref name order.
    let mut entries = std::collections::BTreeMap::new();
    let mut target = None;
    for (mapping, update) in outcome.ref_map.mappings.iter().zip(&updates.updates) {
        if update.mode == Mode::ImplicitTagNotSentByRemote {
            continue;
        }
        let (Some(id), Some(source)) = (mapping.remote.as_id(), mapping.remote.as_name()) else {
            continue;
        };
        // Auto-followed tags outside the received history have no local object.
        let Some(object) = repo.try_find_object(id)? else {
            continue;
        };
        let for_merge = merge_sources
            .iter()
            .any(|reference| reference.as_bstr() == source);
        if for_merge && branch.is_some() {
            let commit = object.peel_to_commit()?;
            target = Some(history::RevisionId::parse(&commit.id.to_string())?);
        }
        entries.entry((!for_merge, source)).or_insert(id);
    }
    ensure!(
        branch.is_none() || target.is_some(),
        "Remote did not provide the requested branch"
    );
    for ((not_for_merge, source), id) in entries {
        let (kind, short) = if let Some(short) = source.strip_prefix(b"refs/heads/") {
            ("branch", short)
        } else if let Some(short) = source.strip_prefix(b"refs/tags/") {
            ("tag", short)
        } else {
            ("ref", source.as_bytes())
        };
        // A remote URL can include credentials. Only persist its name.
        let marker = if not_for_merge { "not-for-merge" } else { "" };
        writeln!(
            file,
            "{id}\t{marker}\t{kind} '{}' of {name}",
            short.as_bstr()
        )?;
    }
    Ok(target)
}

/// Follow Git's default `create` policy. A remote HEAD is metadata, and must not
/// be guessed from commit equality or created when the advertised branch wasn't
/// mapped to the conventional tracking name by this fetch.
fn record_default_head(
    repo: &gix::Repository,
    name: &str,
    refs: &gix::remote::fetch::RefMap,
) -> Result<()> {
    use gix::protocol::handshake::Ref;
    use gix::refs::transaction::{PreviousValue, RefEdit};
    let head_name: gix::refs::FullName = format!("refs/remotes/{name}/HEAD").try_into()?;
    if repo.try_find_reference(head_name.as_bstr())?.is_some() {
        return Ok(());
    }
    let Some(target) = refs
        .remote_refs
        .iter()
        .find_map(|reference| match reference {
            Ref::Symbolic {
                full_ref_name,
                target,
                ..
            } if full_ref_name == "HEAD" => Some(target),
            _ => None,
        })
    else {
        return Ok(());
    };
    let Some(branch) = target.strip_prefix(b"refs/heads/") else {
        return Ok(());
    };
    let mut tracking = BString::from(format!("refs/remotes/{name}/"));
    tracking.extend_from_slice(branch);
    let tracking: gix::refs::FullName = tracking.try_into()?;
    if tracking == head_name
        || !refs.mappings.iter().any(|mapping| {
            mapping.remote.as_name() == Some(target.as_bstr())
                && mapping.local.as_ref().map(|name| name.as_bstr()) == Some(tracking.as_bstr())
        })
        || repo.try_find_reference(tracking.as_bstr())?.is_none()
    {
        return Ok(());
    }
    repo.edit_reference(
        RefEdit::update(
            head_name,
            gix::refs::Target::Symbolic(tracking),
            PreviousValue::MustNotExist,
            "fetch: recording remote HEAD",
        )
        .with_deref(false),
    )?;
    Ok(())
}

/// Specialize configured tracking mappings to one explicitly requested branch.
fn pull_refspecs(
    specs: &[gix::refspec::RefSpec],
    source: &gix::bstr::BStr,
) -> Result<Option<Vec<BString>>> {
    use gix::refspec::{instruction::Fetch, Instruction};
    // Match configured mappings rather than inventing a conventional tracking
    // name. Specializing to this source avoids fetching unrelated branches.
    let item = gix::refspec::match_group::Item {
        full_ref_name: source,
        target: None,
        object: None,
    };
    let outcome =
        gix::refspec::MatchGroup::from_fetch_specs(specs.iter().map(|spec| spec.to_ref()))
            .match_lhs(std::iter::once(item));
    // An explicit Git fetch overrides configured exclusions. Keep that existing
    // porcelain behavior in the fallback, before contacting the remote.
    let request = gix::refspec::parse(source, gix::refspec::parse::Operation::Fetch)?;
    if gix::refspec::MatchGroup::from_fetch_specs(std::iter::once(request).chain(
        specs.iter().map(|spec| spec.to_ref()).filter(|spec| {
            matches!(
                spec.instruction(),
                Instruction::Fetch(Fetch::Exclude { .. })
            )
        }),
    ))
    .match_lhs(std::iter::once(item))
    .mappings
    .is_empty()
    {
        return Ok(None);
    }
    let mut selected = vec![source.to_owned()];
    for mapping in outcome.mappings {
        if let Some(destination) = mapping.rhs {
            let mut spec = BString::default();
            if specs[mapping.spec_index].allow_non_fast_forward() {
                spec.push(b'+');
            }
            spec.extend_from_slice(source);
            spec.push(b':');
            spec.extend_from_slice(&destination);
            selected.push(spec);
        }
    }
    Ok(Some(selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_mappings_preserve_non_utf8_destination_bytes() -> Result<()> {
        let raw = b"+refs/heads/main:refs/remotes/origin/non-utf8-\xff";
        let spec =
            gix::refspec::parse(raw.as_bstr(), gix::refspec::parse::Operation::Fetch)?.to_owned();
        let selected = pull_refspecs(&[spec], "refs/heads/main".into())?.unwrap();
        assert_eq!(
            selected,
            vec![
                BString::from("refs/heads/main"),
                BString::from(raw.as_slice())
            ]
        );
        Ok(())
    }
}
