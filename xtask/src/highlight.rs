use crate::DynError;
use std::collections::HashSet;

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
    ) -> Option<Vec<(usize, usize, String)>> {
        let rope = Rope::from_str(source);
        // None when the grammar isn't built, so callers can skip rather than
        // panic (a no-language run only needs the corpus' grammars built).
        let syntax = Syntax::new(rope.slice(..), language, loader).ok()?;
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
        Some(out)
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
            .ok_or_else(|| format!("could not highlight (grammar for '{lang}' not built?)"))?;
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
    let filter: HashSet<String> = args.into_iter().collect();
    let root = crate::path::tests_highlight();
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for lang_dir in std::fs::read_dir(&root)?.filter_map(Result::ok) {
        if !lang_dir.path().is_dir() {
            continue;
        }
        let lang = lang_dir.file_name().to_string_lossy().into_owned();
        if !filter.is_empty() && !filter.contains(&lang) {
            continue;
        }
        for f in std::fs::read_dir(lang_dir.path())?.filter_map(Result::ok) {
            if f.path().is_file() {
                files.push((lang.clone(), f.path()));
            }
        }
    }
    files.sort();

    let mut errors = 0usize;
    let mut checks = 0usize;
    for (lang, path) in files {
        let language = match loader
            .languages()
            .find(|(_, d)| d.config().language_id == lang)
        {
            Some((language, _)) => language,
            None => {
                return Err(format!("{}: no configured language '{lang}'", path.display()).into())
            }
        };
        let source = std::fs::read_to_string(&path)?;
        let Some(sp) = spans(&loader, &scopes, language, &source) else {
            eprintln!("{}: skipped ('{lang}' grammar not built)", path.display());
            continue;
        };
        let at = |byte: usize| -> Option<&str> {
            sp.iter()
                .find(|(s, e, _)| *s <= byte && byte < *e)
                .map(|(_, _, n)| n.as_str())
        };

        let lines: Vec<&str> = source.lines().collect();
        let mut line_start = Vec::with_capacity(lines.len());
        let mut off = 0usize;
        for l in &lines {
            line_start.push(off);
            off += l.len() + 1;
        }

        let rel = path.strip_prefix(&root).unwrap_or(&path).display();
        let mut base: Option<usize> = None;
        for (li, line) in lines.iter().enumerate() {
            // An assertion line is a comment whose first `^` is preceded only
            // by the comment leader (no alphanumerics), so code like `a ^ b`
            // is never mistaken for one.
            let marker = line
                .find('^')
                .filter(|&c| !line[..c].bytes().any(|b| b.is_ascii_alphanumeric()));
            let Some(col) = marker else {
                if !line.trim().is_empty() {
                    base = Some(li);
                }
                continue;
            };
            let Some(brow) = base else { continue };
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
            let code = lines[brow];
            for c in col..col + len {
                // Skip carets that fall past the code line or over whitespace.
                match code.as_bytes().get(c) {
                    None => continue,
                    Some(b) if b.is_ascii_whitespace() => continue,
                    _ => {}
                }
                checks += 1;
                let got = at(line_start[brow] + c);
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
    }

    if errors > 0 {
        return Err(
            format!("Highlight check failed: {errors} of {checks} assertion(s) wrong").into(),
        );
    }
    println!("Highlight check succeeded ({checks} assertions)");
    Ok(())
}
