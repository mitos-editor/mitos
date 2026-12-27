//! Search a command's candidate files on the plugin worker, using the editor's parsers.

use std::{
    fs::File,
    io::Read,
    path::{Component, Path},
    time::{Duration, Instant},
};

use anyhow::{ensure, Result};
use editor_core::{regex::Regex, Rope};
use language::{syntax::Loader, Syntax};
use plugins::SyntaxMatch;

use super::tool::ToolTarget;

const MAX_MATCHES: usize = 256;
const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

impl ToolTarget {
    pub(super) fn syntax_search(&self, cancel: event::TaskHandle) -> Box<plugins::SyntaxSearch> {
        let loader = self.syntax_loader.clone();
        let workspace = self.workspace.clone();
        Box::new(move |paths, kinds, pattern| {
            let root = workspace.canonicalize()?;
            let deadline = Instant::now() + Duration::from_secs(10);
            let check = || -> Result<()> {
                ensure!(!cancel.is_canceled(), "syntax search cancelled");
                ensure!(
                    Instant::now() < deadline,
                    "syntax search timed out, narrow the file list"
                );
                Ok(())
            };
            let mut remaining = MAX_TOTAL_BYTES;
            let mut results = Vec::new();
            for path in paths {
                check()?;
                let Some(source) = read_source(&root, path)? else {
                    continue;
                };
                remaining = remaining.checked_sub(source.len()).ok_or_else(|| {
                    anyhow::anyhow!("syntax search exceeds 32 MiB, narrow the file list")
                })?;
                if !pattern.is_match(&source) {
                    continue;
                }
                search_file(&loader, path, &source, kinds, pattern, &mut results, check)?;
                if results.len() == MAX_MATCHES {
                    break;
                }
            }
            Ok(results)
        })
    }
}

fn read_source(root: &Path, path: &str) -> Result<Option<String>> {
    ensure!(
        !path.is_empty()
            && !path.contains(char::is_control)
            && Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
        "expected a workspace-relative file"
    );
    // A file can disappear between a tool listing candidates and the command reading it.
    let Ok(path) = root.join(path).canonicalize() else {
        return Ok(None);
    };
    if !path.starts_with(root) || !path.is_file() {
        return Ok(None);
    }
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_FILE_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES || bytes.contains(&0) {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}

fn search_file(
    loader: &Loader,
    path: &str,
    source: &str,
    kinds: &[String],
    pattern: &Regex,
    results: &mut Vec<SyntaxMatch>,
    check: impl Fn() -> Result<()>,
) -> Result<()> {
    let text = Rope::from(source);
    let Some(language) = loader
        .language_for_filename(Path::new(path))
        .or_else(|| loader.language_for_shebang(text.slice(..)))
    else {
        return Ok(());
    };
    let Ok(syntax) = Syntax::new(text.slice(..), language, loader) else {
        return Ok(());
    };
    for hit in pattern.find_iter(source) {
        check()?;
        if hit.is_empty() || hit.len() > 1024 || hit.as_str().contains(['\r', '\n']) {
            continue;
        }
        let start = hit.start() as u32;
        let end = hit.end() as u32;
        // An injected language (including the comment grammar itself) can
        // hide the node that owns this range in the enclosing syntax tree.
        let node_end = syntax
            .layers_for_byte_range(start, end - 1)
            .filter_map(|layer| {
                let root = syntax.layer(layer).tree()?.root_node();
                let node = root.named_descendant_for_byte_range(start, end)?;
                std::iter::successors(Some(node), |n| n.parent())
                    .find(|n| n.is_named() && kinds.iter().any(|kind| kind == n.kind()))
                    .map(|n| n.end_byte() as usize)
            })
            .min();
        let Some(node_end) = node_end else { continue };
        let suffix = source[hit.end()..node_end]
            .chars()
            .take_while(|c| !matches!(c, '\r' | '\n'))
            .take(256)
            .collect();
        results.push(SyntaxMatch {
            path: path.into(),
            line: text.byte_to_line_idx(hit.start(), stdx::rope::LINE_TYPE) as u32 + 1,
            matched: hit.as_str().into(),
            suffix,
        });
        if results.len() == MAX_MATCHES {
            break;
        }
    }
    check()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matches_inside_the_selected_nodes_and_clips_at_their_end() -> Result<()> {
        let loader = language::loader::default_lang_loader(loader::syntax::Resources::default());
        let pattern = Regex::new(r"\b(TODO|FIXME|HACK)\b").unwrap();
        let kinds = [
            "line_comment".into(),
            "block_comment".into(),
            "comment".into(),
        ];
        let mut rows = Vec::new();
        let source = "const TODO: &str = \"// FIXME\";\r\n// α TODO: 中\r\n/*\n * HACK now */ let x = \"TODO\";\n// TODO_LIST";
        for path in ["file.rs", "file.unknown-language"] {
            search_file(
                &loader,
                path,
                source,
                &kinds,
                &pattern,
                &mut rows,
                || Ok(()),
            )?;
        }
        assert_eq!(
            rows.iter()
                .map(|m| (m.line, m.matched.as_str(), m.suffix.as_str()))
                .collect::<Vec<_>>(),
            [(2, "TODO", ": 中"), (4, "HACK", " now */")]
        );
        Ok(())
    }

    #[test]
    fn rejects_parent_paths_and_skips_links_outside_workspace() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("workspace");
        std::fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let file = dir.path().join("external.rs");
        std::fs::write(&file, "// TODO")?;
        assert!(read_source(&root, "../external.rs").is_err());
        assert!(read_source(&root, file.to_str().unwrap()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(file, root.join("link.rs"))?;
            assert!(read_source(&root, "link.rs")?.is_none());
        }
        Ok(())
    }
}
