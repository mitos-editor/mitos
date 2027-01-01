use std::path::Path;

use crate::DynError;

type Span = (usize, usize, String);

pub fn check(args: impl Iterator<Item = String>) -> Result<(), DynError> {
    use editor_core::highlight::HighlightEvent;
    use language::syntax::{Loader, Syntax};
    use language::Language;
    use ropey::Rope;

    // Winning (top-of-stack) capture per byte range, via the real highlighter.
    fn spans(
        loader: &Loader,
        scopes: &[String],
        language: Language,
        source: &str,
    ) -> Result<Vec<Span>, language::syntax::HighlighterError> {
        let rope = Rope::from_str(source);
        let syntax = Syntax::new(rope.slice(..), language, loader)?;
        let mut hl = syntax.highlighter(rope.slice(..), loader, ..);
        let mut active: Vec<u32> = Vec::new();
        let mut start: u32 = 0;
        let len = source.len() as u32;
        let mut out = Vec::new();
        loop {
            let off = hl.next_event_offset();
            let cur = if off == u32::MAX { len } else { off };
            if cur > start
                && let Some(idx) = active.last()
            {
                out.push((start as usize, cur as usize, scopes[*idx as usize].clone()));
            }
            if off == u32::MAX {
                break;
            }
            let (event, highlights) = hl.advance();
            let v: Vec<u32> = highlights.map(|h| h.get()).collect();
            match event {
                HighlightEvent::Refresh => active = v,
                HighlightEvent::Push => active.extend(v),
            }
            start = off;
        }
        Ok(out)
    }

    let scopes: Vec<_> = crate::scopes::inventory()?.into_iter().collect();
    let loader = language::loader::default_lang_loader(loader::syntax::Resources::new(vec![
        crate::path::runtime(),
    ]));
    loader.set_scopes(scopes.clone());

    let args: Vec<String> = args.collect();

    // `--dump <language> <file>`: print the winning capture per span, for
    // discovering the exact `@capture` names when authoring assertions.
    if args.first().map(String::as_str) == Some("--dump") {
        let lang = args
            .get(1)
            .ok_or("usage: highlight-check --dump <language> <file>")?;
        let file = args
            .get(2)
            .ok_or("usage: highlight-check --dump <language> <file>")?;
        let language = loader
            .language_for_name(lang.as_str())
            .ok_or_else(|| format!("unknown language '{lang}'"))?;
        let source = std::fs::read_to_string(file)?;
        let sp = spans(&loader, &scopes, language, &source)
            .map_err(|error| format!("{file}: could not highlight '{lang}': {error:?}"))?;
        for (s, e, scope) in sp {
            let text = &source[s..e];
            if !text.trim().is_empty() {
                println!("{scope}\t{text:?}");
            }
        }
        return Ok(());
    }

    // Corpus mode: nvim-treesitter-style highlight tests laid out under
    // tests/query/highlights/<language-id>/<name>.<ext>. A comment line
    // below the code carries caret assertions whose columns line up with the
    // tokens above:
    //
    //     foo(bar)
    //     // ^ @function
    //     //     ^^^ @variable
    //
    // Each `^` checks the *winning* capture at the column above it; the
    // expected `@capture` must match exactly (a leading `!` negates). This
    // catches precedence bugs query-check cannot — e.g. a call captured on a
    // wrapper node that the inner `(identifier) @variable` then wins.
    let root = crate::path::tests_highlight();
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for lang_dir in std::fs::read_dir(&root)? {
        let lang_dir = lang_dir?;
        if !lang_dir.path().is_dir() {
            continue;
        }
        let lang = lang_dir.file_name().to_string_lossy().into_owned();
        for f in std::fs::read_dir(lang_dir.path())? {
            let f = f?;
            if f.path().is_file() {
                files.push((lang.clone(), f.path()));
            }
        }
    }
    files.sort();

    let mut errors = 0usize;
    let mut checks = 0usize;
    let targeted = !args.is_empty();
    for (lang, path) in crate::select_targets(args, files, |(lang, _)| lang)? {
        let language = loader
            .language_for_name(lang.as_str())
            .ok_or_else(|| format!("{}: no configured language '{lang}'", path.display()))?;
        let rel = path.strip_prefix(&root).unwrap_or(&path);
        if loader.grammar(language)?.is_none() {
            let message = format!("{}: grammar for '{lang}' not built", rel.display());
            if targeted {
                return Err(message.into());
            }
            eprintln!("Skipping {message}");
            continue;
        }
        let source = std::fs::read_to_string(&path)?;
        let spans = spans(&loader, &scopes, language, &source).map_err(|error| {
            format!("{}: could not highlight '{lang}': {error:?}", rel.display())
        })?;
        let (checked, failed) = check_assertions(rel, &source, &spans)?;
        checks += checked;
        errors += failed;
    }

    if checks == 0 {
        return Err("No highlight assertions ran".into());
    }
    if errors > 0 {
        return Err(
            format!("Highlight check failed: {errors} of {checks} assertion(s) wrong").into(),
        );
    }
    println!("Highlight check succeeded ({checks} assertions)");
    Ok(())
}

fn check_assertions(path: &Path, source: &str, spans: &[Span]) -> Result<(usize, usize), DynError> {
    let rel = path.display();
    let mut checks = 0;
    let mut errors = 0;
    let at = |byte: usize| {
        spans
            .iter()
            .find(|(start, end, _)| *start <= byte && byte < *end)
            .map(|(_, _, name)| name.as_str())
    };
    // Only the original lines preserve byte offsets for both LF and CRLF.
    let mut base = None;
    let mut start = 0;
    for (li, raw) in source.split_inclusive('\n').enumerate() {
        let line_start = start;
        start += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        // An assertion line is a comment whose first `^` is preceded only
        // by the comment leader (no alphanumerics), so code like `a ^ b`
        // is never mistaken for one.
        let marker = line
            .find('^')
            .filter(|&c| !line[..c].bytes().any(|b| b.is_ascii_alphanumeric()));
        let Some(col) = marker else {
            if !line.trim().is_empty() {
                base = Some((li, line_start, line));
            }
            continue;
        };
        let Some((brow, offset, code)) = base else {
            continue;
        };
        let len = line[col..].bytes().take_while(|b| *b == b'^').count();
        let mut exp = line[col + len..].trim();
        let negate = exp.starts_with('!');
        if negate {
            exp = exp[1..].trim_start();
        }
        // First whitespace-delimited token after the caret, with a
        // leading `@` stripped — so a trailing comment close (OCaml
        // `*)`, HTML `-->`) isn't swallowed into the expected name.
        let exp = exp
            .trim_start_matches('@')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if exp.is_empty() {
            continue;
        }
        for c in col..col + len {
            // Skip carets that fall past the code line or over whitespace.
            match code.as_bytes().get(c) {
                None => continue,
                Some(b) if b.is_ascii_whitespace() => continue,
                _ => {}
            }
            checks += 1;
            let got = at(offset + c);
            if (got == Some(exp)) != negate {
                continue;
            }
            errors += 1;
            eprintln!(
                "{rel}:{}:{}: expected {}{} but got {}",
                brow + 1,
                c + 1,
                if negate { "not " } else { "" },
                exp,
                got.unwrap_or("<unhighlighted>")
            );
        }
    }
    if checks == 0 {
        return Err(format!("{rel}: no highlight assertions checked").into());
    }
    Ok((checks, errors))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacked_carets_use_the_original_byte_offsets() {
        for newline in ["\n", "\r\n"] {
            let source = ["// 界", "    f()", "//  ^ @function", "//  ^ !@variable"].join(newline);
            let start = source.find("f()").unwrap();
            let spans = [(start, start + 1, "function".to_string())];
            let result = check_assertions(Path::new("calls.rs"), &source, &spans).unwrap();
            assert_eq!(result, (2, 0));
        }
    }

    #[test]
    fn rejects_fixtures_without_a_caret_over_code() {
        for source in ["fn main() {}", "foo()\n//     ^ @function"] {
            let error = check_assertions(Path::new("empty.rs"), source, &[]).unwrap_err();
            assert!(error.to_string().contains("empty.rs"));
        }
    }
}
