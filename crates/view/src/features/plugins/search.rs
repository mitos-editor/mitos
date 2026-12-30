//! Search on the command worker, with the editor's ignore policy and open buffers.
use std::{
    collections::BTreeMap,
    ops::ControlFlow,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{ensure, Result};
use plugins::{OpenFileSnapshot, Position, SearchMatch, SearchResults};

pub(super) fn search(
    root: &Path,
    query: &str,
    files: &BTreeMap<String, OpenFileSnapshot>,
    mut options: search::Options,
    smart_case: bool,
    cancel: event::TaskHandle,
) -> Result<SearchResults> {
    let root = root.canonicalize()?;
    let pattern = editor_core::regex::escape(query);
    let matcher = search::Search::new(&pattern, smart_case)?;
    let documents = files
        .iter()
        .map(|(path, file)| (root.join(path), file.text.clone()))
        .collect();
    let results = Mutex::new(SearchResults {
        matches: Vec::new(),
        truncated: false,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    options.follow_symlinks = false;
    matcher.run_filtered(
        &root,
        &options,
        &documents,
        || cancel.is_canceled() || Instant::now() >= deadline,
        // The native walker can still report file symlinks when it skips directory links.
        |path| !path.is_symlink() && path.canonicalize().is_ok_and(|p| p.starts_with(&root)),
        |hit| {
            let Some(path) = hit.path.strip_prefix(&root).ok().and_then(Path::to_str) else {
                return ControlFlow::Continue(());
            };
            let mut output = results.lock().unwrap();
            if output.matches.len() >= 256 || path.len() > 1024 || path.contains(char::is_control) {
                output.truncated = true;
                return ControlFlow::Break(());
            }
            if let (Ok(line), Ok(column)) =
                (hit.line_start.try_into(), hit.match_start_col.try_into())
            {
                output.matches.push(SearchMatch {
                    path: path.into(),
                    position: Position { line, column },
                });
            } else {
                output.truncated = true;
            }
            ControlFlow::Continue(())
        },
    );
    ensure!(!cancel.is_canceled(), "workspace search cancelled");
    let mut output = results.into_inner().unwrap();
    output.truncated |= Instant::now() >= deadline;
    output.matches.sort_by(|a, b| {
        let at = |hit: &SearchMatch| (hit.position.line, hit.position.column);
        a.path.cmp(&b.path).then_with(|| at(a).cmp(&at(b)))
    });
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn search_uses_unsaved_text_and_ignores_links_and_ignored_files() -> Result<()> {
        let root = tempfile::tempdir()?;
        let write = |path: &str, text: &str| fs::write(root.path().join(path), text);
        write("active", "saved")?;
        write(".ignore", "excluded\n")?;
        write("excluded", "a.b")?;
        write("different", "a-b")?;
        #[cfg(unix)]
        let outside = tempfile::NamedTempFile::new()?;
        #[cfg(unix)]
        {
            fs::write(outside.path(), "a.b")?;
            std::os::unix::fs::symlink(outside.path(), root.path().join("link"))?;
        }
        let files = BTreeMap::from([(
            "active".into(),
            OpenFileSnapshot {
                text: editor_core::Rope::from("first\n界a.b a.b\n"),
                modified: true,
                language: None,
            },
        )]);
        let mut controller = event::TaskController::new();
        let run = |token| {
            search(
                root.path(),
                "a.b",
                &files,
                search::Options::default(),
                true,
                token,
            )
        };
        let result = run(controller.restart())?;
        assert_eq!(result.matches.len(), 1);
        let found = &result.matches[0];
        assert_eq!(
            (
                found.path.as_str(),
                found.position.line,
                found.position.column
            ),
            ("active", 1, 1)
        );
        assert!(!result.truncated);
        write("many", &"a.b\n".repeat(300))?;
        let result = run(controller.restart())?;
        assert_eq!(result.matches.len(), 256);
        assert!(result.truncated);
        let cancelled = controller.restart();
        controller.cancel();
        assert!(run(cancelled).is_err());
        Ok(())
    }
}
