use stdx::path;
use term::application::TestApplication;
use view::{
    doc,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
};

use super::*;

mod buffers;
mod insert;
mod movement;
mod replace;
mod reverse_selection_contents;
mod rotate_selection_contents;
mod search;
mod sort;
#[cfg(feature = "git")]
mod vcs;
mod write;

#[tokio::test(flavor = "multi_thread")]
async fn case_menu_converts_selections_in_normal_and_select_modes() -> anyhow::Result<()> {
    for (prefix, shortcut, expected) in [
        ("`", "s", "xml_http_request / café_au_lait\n"),
        ("v`", "K", "XML-HTTP-REQUEST / CAFÉ-AU-LAIT\n"),
    ] {
        let mut app = AppBuilder::new()
            .with_input_text("#[XMLHttpRequest|]# / #(CaféAuLait|)#\n")
            .build()?;

        helpers::keys(&mut app, prefix).await?;
        let info = app.editor.autoinfo.as_ref().expect("case menu");
        assert_eq!(info.title, "Case");
        assert!(info.text.contains("s  Switch to snake_case"));
        assert!(info.text.contains("K  Switch to SHOUTY-KEBAB-CASE"));
        assert_eq!(
            doc!(app.editor).text().to_string(),
            "XMLHttpRequest / CaféAuLait\n"
        );

        helpers::keys(&mut app, shortcut).await?;
        assert_eq!(doc!(app.editor).text().to_string(), expected);
        assert!(app.editor.autoinfo.is_none());
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn named_register_and_count_survive_pending_keymap() -> anyhow::Result<()> {
    let mut config = test_config();
    let source = "[keys.normal.g]\nz = [\"select_line_below\", \"yank\"]".to_owned();
    config.keys =
        term::config::Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
            .unwrap()
            .keys;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_input_text("#[|]#one\ntwo\nthree\nfour\n")
        .build()?;
    helpers::keys(&mut app, "\"a3g").await?;
    assert_eq!(app.interaction.count.map(|count| count.get()), Some(3));
    assert_eq!(app.interaction.selected_register, Some('a'));
    helpers::keys(&mut app, "z").await?;
    assert_eq!(
        app.editor.first_register_value('a').unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(app.interaction.count.is_none());
    assert!(app.interaction.selected_register.is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn select_all_diagnostics_inside_selection() -> anyhow::Result<()> {
    use ::diagnostics::{
        Diagnostic, DiagnosticProvider, DiagnosticTag, LanguageServerId, Severity,
    };
    use stdx::range::Range as DiagnosticRange;

    let mut app = AppBuilder::new()
        .with_input_text(indoc! {"\
            #[|]#aaa
            bbb
            ccc
        "})
        .build()?;

    let provider = DiagnosticProvider::Lsp {
        server_id: LanguageServerId::default(),
        identifier: None,
    };

    {
        let (_view, doc) = view::current!(app.editor);
        doc.replace_diagnostics(
            [
                Diagnostic {
                    range: DiagnosticRange { start: 0, end: 3 },
                    ends_at_word: true,
                    starts_at_word: true,
                    zero_width: false,
                    line: 0,
                    message: "first".into(),
                    severity: Some(Severity::Error),
                    code: None,
                    provider: provider.clone(),
                    tags: Vec::<DiagnosticTag>::new(),
                    source: None,
                    data: None,
                },
                Diagnostic {
                    range: DiagnosticRange { start: 8, end: 11 },
                    ends_at_word: true,
                    starts_at_word: true,
                    zero_width: false,
                    line: 2,
                    message: "second".into(),
                    severity: Some(Severity::Warning),
                    code: None,
                    provider,
                    tags: Vec::<DiagnosticTag>::new(),
                    source: None,
                    data: None,
                },
            ],
            &[],
            None,
        );
    }

    test_key_sequence(
        &mut app,
        Some("%mId"),
        Some(&|app| {
            let (view, doc) = view::current_ref!(app.editor);
            assert_eq!(
                indoc! {"\
                    #[aaa|]#
                    bbb
                    #(ccc|)#
                "},
                editor_core::test::plain(doc.text().slice(..), doc.selection(view.id))
            );
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn select_one_or_all_tree_sitter_parameters() -> anyhow::Result<()> {
    for (keys, expected) in [
        ("mia", "fn foo(#[first: i32|]#, second: bool) {}\n"),
        ("%mIa", "fn foo(#[first: i32|]#, #(second: bool|)#) {}\n"),
    ] {
        test_with_config(
            AppBuilder::new().with_file("foo.rs", None),
            ("fn foo(f#[|]#irst: i32, second: bool) {}\n", keys, expected),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn select_all_word_textobjects_inside_selection() -> anyhow::Result<()> {
    test((
        indoc! {"\
            #[|]#one two three
        "},
        "%mIw",
        indoc! {"\
            #[one|]# #(two|)# #(three|)#
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn word_bounded_search_scopes_every_alternative() -> anyhow::Result<()> {
    use stdx::rope::RopeSliceExt;
    use view::features::buffer_search::Query;

    let mut config = test_config();
    config.keys = term::config::Config::load(
        Ok(&"[keys.normal]\nF7 = 'make_search_word_bounded'".to_owned()),
        Err(term::config::ConfigLoadError::default()),
    )
    .unwrap()
    .keys;
    let mut app = AppBuilder::new().with_config(config).build()?;
    for pattern in [
        "foo|bar",
        r"\bfoo|bar\b",
        r"\bfoo|bar",
        r"(?i:foo|bar)",
        r"(?i)foo|bar",
        r"f\x{6f}o|bar",
        "(?x)foo | bar # trailing comment",
        "(?x)foo | bar # UPPERCASE comment",
        r"\b(?:foo|bar)\b",
    ] {
        app.editor.registers.push('/', pattern.to_owned())?;
        helpers::keys(&mut app, "<F7>").await?;
        let bounded = app.editor.first_register_value('/').unwrap().into_owned();
        let regex = editor_core::regex::Regex::new(&bounded)?;
        assert_eq!(
            regex
                .find_iter("foo foobar xbar bar")
                .map(|matched| matched.as_str())
                .collect::<Vec<_>>(),
            ["foo", "bar"],
            "pattern: {pattern}"
        );
        for sample in ["FOO", "BAR"] {
            let text = editor_core::Rope::from(sample);
            let before = Query::new(pattern, true, false)?;
            let after = Query::new(&bounded, true, false)?;
            assert_eq!(
                before.regex().is_match(text.slice(..).regex_input()),
                after.regex().is_match(text.slice(..).regex_input()),
                "smart-case changed for {pattern}"
            );
        }
        helpers::keys(&mut app, "<F7>").await?;
        assert_eq!(app.editor.first_register_value('/').unwrap(), bounded);
    }
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn search_selection_detect_word_boundaries_at_eof() -> anyhow::Result<()> {
    // <https://github.com/helix-editor/helix/issues/12609>
    test((
        indoc! {"\
            #[o|]#ne
            two
            three"},
        "gej*h",
        indoc! {"\
            one
            two
            three#[
            |]#"},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn search_selection_detect_word_boundaries_on_unicode() -> anyhow::Result<()> {
    let mut app = AppBuilder::new()
        .with_input_text("中#[文|]# 中文字 文\n")
        .build()?;

    test_key_sequence(
        &mut app,
        Some("*n"),
        Some(&|app| {
            assert_eq!(app.editor.first_register_value('/').unwrap(), r"文\b");
            let (view, doc) = view::current_ref!(app.editor);
            assert_eq!(
                editor_core::test::plain(doc.text().slice(..), doc.selection(view.id)),
                "中文 中文字 #[文|]#\n"
            );
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn search_prev_from_past_last_match_without_wrap_around() -> anyhow::Result<()> {
    let mut config = test_config();
    config.editor.search.wrap_around = false;

    test_with_config(
        AppBuilder::new().with_config(config),
        (
            indoc! {"\
                pub one
                #[pub|]# two
                three"},
            "*lllllN",
            indoc! {"\
                pub one
                #[pub|]# two
                three"},
        ),
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_selection_duplication() -> anyhow::Result<()> {
    // Forward
    test((
        indoc! {"\
            #[lo|]#rem
            ipsum
            dolor
            "},
        "CC",
        indoc! {"\
            #(lo|)#rem
            #(ip|)#sum
            #[do|]#lor
            "},
    ))
    .await?;

    // Backward
    test((
        indoc! {"\
            #[|lo]#rem
            ipsum
            dolor
            "},
        "CC",
        indoc! {"\
            #(|lo)#rem
            #(|ip)#sum
            #[|do]#lor
            "},
    ))
    .await?;

    // Copy the selection to previous line, skipping the first line in the file
    test((
        indoc! {"\
            test
            #[testitem|]#
            "},
        "<A-C>",
        indoc! {"\
            test
            #[testitem|]#
            "},
    ))
    .await?;

    // Copy the selection to previous line, including the first line in the file
    test((
        indoc! {"\
            test
            #[test|]#
            "},
        "<A-C>",
        indoc! {"\
            #[test|]#
            #(test|)#
            "},
    ))
    .await?;

    // Copy the selection to next line, skipping the last line in the file
    test((
        indoc! {"\
            #[testitem|]#
            test
            "},
        "C",
        indoc! {"\
            #[testitem|]#
            test
            "},
    ))
    .await?;

    // Copy the selection to next line, including the last line in the file
    test((
        indoc! {"\
            #[test|]#
            test
            "},
        "C",
        indoc! {"\
            #(test|)#
            #[test|]#
            "},
    ))
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_goto_file_impl() -> anyhow::Result<()> {
    let file = tempfile::NamedTempFile::new()?;

    fn match_paths(app: &TestApplication, matches: Vec<&str>) -> usize {
        app.editor
            .documents()
            .filter_map(|d| d.path()?.file_name())
            .filter(|n| matches.iter().any(|m| *m == n.to_string_lossy()))
            .count()
    }

    // Single selection
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("ione.js<esc>%gf"),
        Some(&|app| {
            assert_eq!(1, match_paths(app, vec!["one.js"]));
        }),
        false,
    )
    .await?;

    // Multiple selection
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("ione.js<ret>two.js<esc>%<A-s>gf"),
        Some(&|app| {
            assert_eq!(2, match_paths(app, vec!["one.js", "two.js"]));
        }),
        false,
    )
    .await?;

    // Cursor on first quote
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("iimport 'one.js'<esc>B;gf"),
        Some(&|app| {
            assert_eq!(1, match_paths(app, vec!["one.js"]));
        }),
        false,
    )
    .await?;

    // Cursor on last quote
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("iimport 'one.js'<esc>bgf"),
        Some(&|app| {
            assert_eq!(1, match_paths(app, vec!["one.js"]));
        }),
        false,
    )
    .await?;

    // ';' is behind the path
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("iimport 'one.js';<esc>B;gf"),
        Some(&|app| {
            assert_eq!(1, match_paths(app, vec!["one.js"]));
        }),
        false,
    )
    .await?;

    // allow numeric values in path
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("iimport 'one123.js'<esc>B;gf"),
        Some(&|app| {
            assert_eq!(1, match_paths(app, vec!["one123.js"]));
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_picker_quicklist_navigation() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let alpha = dir.path().join("alpha.rs");
    let beta = dir.path().join("beta.rs");
    std::fs::write(&alpha, "fn alpha() {}\n")?;
    std::fs::write(&beta, "fn beta() {}\n")?;

    test_key_sequence(
        &mut AppBuilder::new()
            .with_file(&alpha, None)
            .with_file(&beta, None)
            .build()?,
        Some("<space>balpha<C-q><esc>]q"),
        Some(&|app| {
            let doc = doc!(app.editor);
            let expected = path::normalize(&alpha);
            assert_eq!(doc.path(), Some(expected.as_path()));
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_quicklist_navigation_from_empty_scratch_buffer() -> anyhow::Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), "alpha\n")?;

    let mut app = AppBuilder::new().build()?;
    app.editor.replace_quicklist(vec![QuicklistEntry {
        target: QuicklistTarget::Path(file.path().to_path_buf()),
        position: QuicklistPosition::LineRange { start: 0, end: 0 },
    }]);

    test_key_sequence(
        &mut app,
        Some("]q"),
        Some(&|app| {
            let doc = doc!(app.editor);
            let expected = path::normalize(file.path());
            assert_eq!(doc.path(), Some(expected.as_path()));
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_quicklist_motion_pushes_pre_jump_location_to_jumplist() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("quicklist.rs");
    std::fs::write(&file, "alpha\nbeta\ngamma\n")?;

    let mut app = AppBuilder::new().with_file(&file, None).build()?;

    let initial_cursor = 0;
    {
        let (view, doc) = view::current!(app.editor);
        doc.set_selection(view.id, editor_core::Selection::point(initial_cursor));
        view.sync_changes(doc);
    }
    app.editor.replace_quicklist(vec![QuicklistEntry {
        target: QuicklistTarget::Path(file.clone()),
        position: QuicklistPosition::LineRange { start: 1, end: 1 },
    }]);

    test_key_sequence(
        &mut app,
        Some("]q<C-o>"),
        Some(&|app| {
            let (view, doc) = view::current_ref!(app.editor);
            assert_eq!(
                doc.selection(view.id)
                    .primary()
                    .cursor(doc.text().slice(..)),
                initial_cursor,
            );
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_quicklist_picker_navigation() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let alpha = dir.path().join("alpha.rs");
    let beta = dir.path().join("beta.rs");
    std::fs::write(&alpha, "fn alpha() {}\n")?;
    std::fs::write(&beta, "fn beta() {}\n")?;

    test_key_sequence(
        &mut AppBuilder::new()
            .with_file(&alpha, None)
            .with_file(&beta, None)
            .build()?,
        Some("<space>balpha<C-q><esc><space>q<ret>"),
        Some(&|app| {
            let doc = doc!(app.editor);
            let expected = path::normalize(&alpha);
            assert_eq!(doc.path(), Some(expected.as_path()));
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_picker_quicklist_preserves_unsaved_buffer_entries() -> anyhow::Result<()> {
    test_key_sequence(
        &mut AppBuilder::new().with_input_text("#[hello|]#").build()?,
        Some("<space>b<C-q><esc>]q"),
        Some(&|app| {
            let doc = doc!(app.editor);
            assert_eq!(doc.path(), None);
            helpers::assert_status_not_error(&app.editor);
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_failed_quicklist_motion_does_not_pollute_jumplist() -> anyhow::Result<()> {
    test_key_sequence(
        &mut AppBuilder::new().build()?,
        Some("]q"),
        Some(&|app| {
            let (view, _) = view::current_ref!(app.editor);
            assert_eq!(view.jumps.iter().count(), 1);
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_jumplist_picker_quicklist_preserves_exact_selection() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("jumplist.rs");
    std::fs::write(&file, "alpha\nbeta\ngamma\n")?;

    let mut app = AppBuilder::new().with_file(&file, None).build()?;

    let selection = editor_core::Selection::single(6, 10);
    {
        let (view, doc) = view::current!(app.editor);
        doc.set_selection(view.id, selection.clone());
        view.push_jump(doc, (doc.id(), selection.clone()));
    }

    test_key_sequence(
        &mut app,
        Some("<space>j<C-q><esc>]q"),
        Some(&|app| {
            let (view, doc) = view::current_ref!(app.editor);
            assert_eq!(doc.selection(view.id), &selection);
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_syntax_symbol_quicklist_preserves_exact_declaration_selection() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("symbols.rs");
    std::fs::write(&file, "fn alpha() {}\nfn banana() {}\n")?;

    test_key_sequence(
        &mut AppBuilder::new().with_file(&file, None).build()?,
        Some("<space>sbanana<C-q><esc>]q"),
        Some(&|app| {
            let (view, doc) = view::current_ref!(app.editor);
            let text = doc.text().slice(..);
            assert_eq!(
                doc.selection(view.id).primary().fragment(text),
                "fn banana() {}"
            );
        }),
        false,
    )
    .await?;

    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn test_multi_selection_paste() -> anyhow::Result<()> {
    test((
        indoc! {"\
            #[|lorem]#
            #(|ipsum)#
            #(|dolor)#
            "},
        "yp",
        indoc! {"\
            lorem#[|lorem]#
            ipsum#(|ipsum)#
            dolor#(|dolor)#
            "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_multi_selection_shell_commands() -> anyhow::Result<()> {
    // pipe
    test((
        indoc! {"\
            #[|lorem]#
            #(|ipsum)#
            #(|dolor)#
            "},
        "|echo foo<ret>",
        indoc! {"\
            #[|foo]#
            #(|foo)#
            #(|foo)#"
        },
    ))
    .await?;

    // insert-output
    test((
        indoc! {"\
            #[|lorem]#
            #(|ipsum)#
            #(|dolor)#
            "},
        "!echo foo<ret>",
        indoc! {"\
            #[|foo]#lorem
            #(|foo)#ipsum
            #(|foo)#dolor
            "},
    ))
    .await?;

    // append-output
    test((
        indoc! {"\
            #[|lorem]#
            #(|ipsum)#
            #(|dolor)#
            "},
        "<A-!>echo foo<ret>",
        indoc! {"\
            lorem#[|foo]#
            ipsum#(|foo)#
            dolor#(|foo)#
            "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_shell_commands_preserve_their_editing_behavior() -> anyhow::Result<()> {
    for (command, expected) in [
        (":pipe echo out<ret>", "a#[|out]#d\n"),
        (":pipe-to echo unused<ret>", "a#[|bc]#d\n"),
        (":insert-output echo out<ret>", "a#[|out]#bcd\n"),
        (":append-output echo out<ret>", "abc#[|out]#d\n"),
    ] {
        test(("a#[|bc]#d\n", command, expected)).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_undo_redo() -> anyhow::Result<()> {
    // A jumplist selection is created at a point which is undone.
    //
    // * 2[<space>   Add two newlines at line start. We're now on line 3.
    // * <C-s>       Save the selection on line 3 in the jumplist.
    // * u           Undo the two newlines. We're now on line 1.
    // * <C-o><C-i>  Jump forward an back again in the jumplist. This would panic
    //               if the jumplist were not being updated correctly.
    test((
        "#[|]#",
        "2[<space><C-s>u<C-o><C-i>",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    // A jumplist selection is passed through an edit and then an undo and then a redo.
    //
    // * [<space>    Add a newline at line start. We're now on line 2.
    // * <C-s>       Save the selection on line 2 in the jumplist.
    // * kd          Delete line 1. The jumplist selection should be adjusted to the new line 1.
    // * uU          Undo and redo the `kd` edit.
    // * <C-o>       Jump back in the jumplist. This would panic if the jumplist were not being
    //               updated correctly.
    // * <C-i>       Jump forward to line 1.
    test((
        "#[|]#",
        "[<space><C-s>kduU<C-o><C-i>",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    // In this case we 'redo' manually to ensure that the transactions are composing correctly.
    test((
        "#[|]#",
        "[<space>u[<space>u",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_extend_line() -> anyhow::Result<()> {
    // extend with line selected then count
    test((
        indoc! {"\
            #[l|]#orem
            ipsum
            dolor
            
            "},
        "x2x",
        indoc! {"\
            #[lorem
            ipsum
            dolor\n|]#
            
            "},
    ))
    .await?;

    // extend with count on partial selection
    test((
        indoc! {"\
            #[l|]#orem
            ipsum
            
            "},
        "2x",
        indoc! {"\
            #[lorem
            ipsum\n|]#
            
            "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_character_info() -> anyhow::Result<()> {
    // UTF-8, single byte
    test_key_sequence(
        &mut helpers::AppBuilder::new().build()?,
        Some("ih<esc>h:char<ret>"),
        Some(&|app| {
            assert_eq!(
                r#""h" (U+0068) Dec 104 Hex 68 Cat Ll"#,
                app.editor.get_status().unwrap().0
            );
        }),
        false,
    )
    .await?;

    // UTF-8, multi-byte
    test_key_sequence(
        &mut helpers::AppBuilder::new().build()?,
        Some("ië<esc>h:char<ret>"),
        Some(&|app| {
            assert_eq!(
                r#""ë" (U+0065 U+0308) Hex 65 + cc 88 Cat Ll + Mn"#,
                app.editor.get_status().unwrap().0
            );
        }),
        false,
    )
    .await?;

    // Multiple characters displayed as one, escaped characters
    test_key_sequence(
        &mut helpers::AppBuilder::new().build()?,
        Some(":line<minus>ending crlf<ret>:char<ret>"),
        Some(&|app| {
            assert_eq!(
                r#""\r\n" (U+000d U+000a) Hex 0d + 0a Cat Cc + Cc"#,
                app.editor.get_status().unwrap().0
            );
        }),
        false,
    )
    .await?;

    // Non-UTF-8
    test_key_sequence(
        &mut helpers::AppBuilder::new().build()?,
        Some(":encoding ascii<ret>ih<esc>h:char<ret>"),
        Some(&|app| {
            assert_eq!(
                r#""h" Dec 104 Hex 68 Cat Ll"#,
                app.editor.get_status().unwrap().0
            );
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_delete_char_backward() -> anyhow::Result<()> {
    // don't panic when deleting overlapping ranges
    test(("#(x|)# #[x|]#", "c<space><backspace><esc>", "#[\n|]#")).await?;
    test((
        "#( |)##( |)#a#( |)#axx#[x|]#a",
        "li<backspace><esc>",
        "#(a|)##(|a)#xx#[|a]#",
    ))
    .await?;

    Ok(())
}

// Cursor behavior is different when the text is created in the buffer vs loaded from a file.
// This test will not work for reproducing the crash or verifying the result after the fix.
// // #[tokio::test(flavor = "multi_thread")]
// async fn test_try_restore_indent() -> anyhow::Result<()> {
//     test((" #[ |]#foo\na#( |)#bar\n", "o<C-u><esc>", " foo\n#[\n|]#a bar\n#(\n|)#")).await?;
//     Ok(())
// }

#[tokio::test(flavor = "multi_thread")]
async fn test_try_restore_indent() -> anyhow::Result<()> {
    // Bug: 15228 try_restore_indent uses primary cursor position for all selections,
    // causing invalid range errors when multiple cursors are on different lines
    let file = temp_file_with_contents("  foo\na bar\n")?;
    test_key_sequence(
        &mut AppBuilder::new().with_file(file.path(), None).build()?,
        Some("jl<A-C>o<C-u><esc>"),
        None,
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_delete_word_backward() -> anyhow::Result<()> {
    // don't panic when deleting overlapping ranges
    test(("fo#[o|]#ba#(r|)#", "a<C-w><esc>", "#[\n|]#")).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_delete_word_forward() -> anyhow::Result<()> {
    // don't panic when deleting overlapping ranges
    test(("fo#[o|]#b#(|ar)#", "i<A-d><esc>", "fo#[\n|]#")).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_delete_char_forward() -> anyhow::Result<()> {
    test((
        indoc! {"\
                #[abc|]#def
                #(abc|)#ef
                #(abc|)#f
                #(abc|)#
            "},
        "a<del><esc>",
        indoc! {"\
                #[abc|]#ef
                #(abc|)#f
                #(abc|)#
                #(abc|)#
            "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_insert_with_indent() -> anyhow::Result<()> {
    const INPUT: &str = indoc! { "
        #[f|]#n foo() {
            if let Some(_) = None {

            }
         
        }

        fn bar() {

        }
        "
    };

    // Splitting the forward whole-buffer selection keeps the last line primary.
    // insert_at_line_start
    test((
        INPUT,
        ":lang rust<ret>%<A-s>I",
        indoc! { "
            #(f|)#n foo() {
                #(i|)#f let Some(_) = None {
                    #(\n|)#
                #(}|)#
            #( |)#
            #(}|)#
            #(\n|)#
            #(f|)#n bar() {
                #(\n|)#
            #[}|]#
            "
        },
    ))
    .await?;

    // insert_at_line_end
    test((
        INPUT,
        ":lang rust<ret>%<A-s>A",
        indoc! { "
            fn foo() {#(\n|)#
                if let Some(_) = None {#(\n|)#
                    #(\n|)#
                }#(\n|)#
             #(\n|)#
            }#(\n|)#
            #(\n|)#
            fn bar() {#(\n|)#
                #(\n|)#
            }#[\n|]#
            "
        },
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_open_below_last_line_of_extended_body() -> anyhow::Result<()> {
    // A new line past the end of an off-side body is claimed by its `@extend`
    // scope, so it keeps the body's indent
    test((
        indoc! { "
            def foo():
                #[x|]# = 1
            "
        },
        ":lang python<ret>o",
        indoc! { "
            def foo():
                x = 1
                #[\n|]#
            "
        },
    ))
    .await?;

    // ...unless `@extend.prevent-once` stops the extension
    test((
        indoc! { "
            def foo():
                #[p|]#ass
            "
        },
        ":lang python<ret>o",
        indoc! { "
            def foo():
                pass
            #[\n|]#
            "
        },
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_open_below_closed_yuck_list() -> anyhow::Result<()> {
    test(("(#[b|]#ox)\n", ":lang yuck<ret>o", "(box)\n#[\n|]#")).await?;

    // Closing an inner list keeps the enclosing list's indentation.
    test((
        indoc! { "
            (box
              (#[l|]#abel :text \"hi\")
            )
        " },
        ":lang yuck<ret>o",
        indoc! { "
            (box
              (label :text \"hi\")
              #[\n|]#
            )
        " },
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_open_below_closed_amber_function() -> anyhow::Result<()> {
    test((
        indoc! { "
            fun foo() {
                echo \"hi\"
            #[}|]#
        " },
        ":lang amber<ret>o",
        indoc! { "
            fun foo() {
                echo \"hi\"
            }
            #[\n|]#
        " },
    ))
    .await?;

    // Closing an inner block keeps the enclosing function's indentation.
    test((
        indoc! { "
            fun foo() {
                if true {
                    echo \"hi\"
                #[}|]#
            }
        " },
        ":lang amber<ret>o",
        indoc! { "
            fun foo() {
                if true {
                    echo \"hi\"
                }
                #[\n|]#
            }
        " },
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_insert_newline_after_last_gdscript_body_line() -> anyhow::Result<()> {
    test((
        "func foo():\n\tprint(#[1|]#)\n",
        ":lang gdscript<ret>A<ret>",
        "func foo():\n\tprint(1)\n\t#[\n|]#",
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn test_join_selections() -> anyhow::Result<()> {
    test((
        indoc! {"\
            #[a|]#bc
            def
        "},
        "J",
        indoc! {"\
            #[a|]#bc def
        "},
    ))
    .await?;

    test((
        indoc! {"\
            #[a|]#bc

            def
        "},
        "JJ",
        indoc! {"\
            #[a|]#bc def
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_join_selections_space() -> anyhow::Result<()> {
    test((
        indoc! {"\
            #[a

            b

            c

            d

            e|]#
        "},
        "<A-J>",
        indoc! {"\
            a#[ |]#b#( |)#c#( |)#d#( |)#e
        "},
    ))
    .await?;

    test((
        indoc! {"\
            #[a|]#bc
            def
        "},
        "<A-J>",
        indoc! {"\
            abc#[ |]#def
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_join_selections_comment() -> anyhow::Result<()> {
    test((
        indoc! {"\
            /// #[a|]#bc
            /// def
        "},
        ":lang rust<ret>J",
        indoc! {"\
            /// #[a|]#bc def
        "},
    ))
    .await?;

    // Only join if the comment token matches the previous line.
    test((
        indoc! {"\
            #[| // a
            // b
            /// c
            /// d
            e
            /// f
            // g]#
        "},
        ":lang rust<ret>J",
        indoc! {"\
            #[| // a b /// c d e f // g]#
        "},
    ))
    .await?;

    test((
        "#[|\t// Join comments
\t// with indent]#",
        ":lang go<ret>J",
        "#[|\t// Join comments with indent]#",
    ))
    .await?;

    test((
        indoc! {"\
            #[|// Join comments
            // through injected comment syntax]#
        "},
        ":lang go<ret>J",
        indoc! {"\
            #[|// Join comments through injected comment syntax]#
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_toggle_comments_inside_comment_injection() -> anyhow::Result<()> {
    // A `//` line comment's text is injected as the `comment` language, which has no
    // comment-tokens of its own. With the cursor inside the comment, toggling must
    // resolve tokens from the enclosing language and un-comment the line,
    // not fall back to the hardcoded default `#`.
    test((
        indoc! {"\
            // #[a|]#bc
        "},
        ":lang rust<ret><space>c",
        indoc! {"\
            #[a|]#bc
        "},
    ))
    .await?;

    // A `///` doc comment's text is injected as markdown (no line comment token of
    // its own). Toggling must strip the whole `///` marker via Rust's tokens rather
    // than insert a markdown `<!-- -->` inside or leave a stray `/`.
    test((
        indoc! {"\
            /// #[a|]#bc
        "},
        ":lang rust<ret><space>c",
        indoc! {"\
            #[a|]#bc
        "},
    ))
    .await?;

    // Likewise for the `//!` inner doc comment marker.
    test((
        indoc! {"\
            //! #[a|]#bc
        "},
        ":lang rust<ret><space>c",
        indoc! {"\
            #[a|]#bc
        "},
    ))
    .await?;

    // Commenting a normal code line still uses the top-level language's token
    // (no injection layer at the cursor), no regression for the common case.
    test((
        indoc! {"\
            #[l|]#et x = 5;
        "},
        ":lang rust<ret><space>c",
        indoc! {"\
            // #[l|]#et x = 5;
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_read_file() -> anyhow::Result<()> {
    let mut file = tempfile::NamedTempFile::new()?;
    let contents_to_read = "some contents";
    let output_file = helpers::temp_file_with_contents(contents_to_read)?;

    test_key_sequence(
        &mut helpers::AppBuilder::new()
            .with_file(file.path(), None)
            .build()?,
        Some(&format!(":r {:?}<ret><esc>:w<ret>", output_file.path())),
        Some(&|app| {
            assert!(!app.editor.is_err(), "error: {:?}", app.editor.get_status());
        }),
        false,
    )
    .await?;

    let expected_contents = LineFeedHandling::Native.apply(contents_to_read);
    helpers::assert_file_has_content(&mut file, &expected_contents)?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn pending_key_help_follows_nested_surround_commands() -> anyhow::Result<()> {
    let mut app = AppBuilder::new().with_input_text("(#[|a]#)\n").build()?;
    helpers::keys(&mut app, "mr").await?;
    assert!(helpers::screen(&app).contains("Replace surrounding pair of"));
    helpers::keys(&mut app, "(").await?;
    let screen = helpers::screen(&app);
    assert!(!screen.contains("Replace surrounding pair of"));
    assert!(screen.contains("Replace with a pair of"));
    helpers::keys(&mut app, "[").await?;
    assert_eq!(doc!(app.editor).text(), "[a]\n");
    assert!(!helpers::screen(&app).contains("Replace with a pair of"));

    for (keys, title) in [("\"", "Select register"), ("mi", "Match inside")] {
        helpers::keys(&mut app, keys).await?;
        assert!(helpers::screen(&app).contains(title));
        helpers::keys(&mut app, "<esc>").await?;
        assert!(!helpers::screen(&app).contains(title));
    }
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn canceling_surround_replacement_restores_only_the_preview_selection() -> anyhow::Result<()>
{
    test(("(#[|a]#)", "mr(<C-c>", "(#[|a]#)")).await?;

    let mut app = AppBuilder::new().with_input_text("(#[|a]#)\n").build()?;
    let view = app.editor.tree.focus();
    let doc = doc!(app.editor).id();
    let original = doc!(app.editor).selection(view).clone();
    helpers::keys(&mut app, "mr(").await?;
    assert_ne!(doc!(app.editor).selection(view), &original);

    // Cancel after focus moves to another document.
    app.editor.new_file(view::editor::Action::VerticalSplit);
    let other_view = app.editor.tree.focus();
    let other = doc!(app.editor).selection(other_view).clone();
    helpers::keys(&mut app, "<C-c>").await?;
    assert_eq!(doc!(app.editor).selection(other_view), &other);
    assert_eq!(app.editor.document(doc).unwrap().selection(view), &original);
    assert!(!helpers::screen(&app).contains("Replace with a pair of"));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_clears_jump_labels_while_waiting_for_either_key() -> anyhow::Result<()> {
    let mut config = test_config();
    config.editor.jump_label_alphabet = vec!['a', 'b'];
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_input_text("#[|h]#i next word\n")
        .build()?;
    for keys in ["gw", "gwa"] {
        helpers::keys(&mut app, keys).await?;
        assert!(!helpers::screen(&app).contains("next word"));
        helpers::keys(&mut app, "<C-c>").await?;
        assert!(helpers::screen(&app).contains("hi next word"));
    }
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn surround_delete() -> anyhow::Result<()> {
    // Test `surround_delete` when head < anchor
    test(("(#[|  ]#)", "mdm", "#[|  ]#")).await?;
    test(("(#[|  ]#)", "md(", "#[|  ]#")).await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn surround_replace_ts() -> anyhow::Result<()> {
    const INPUT: &str = r#"\
fn foo() {
    if let Some(_) = None {
        testing!("f#[|o]#o)");
    }
}
"#;
    test((
        INPUT,
        ":lang rust<ret>mrm'",
        r#"\
fn foo() {
    if let Some(_) = None {
        testing!('f#[|o]#o)');
    }
}
"#,
    ))
    .await?;

    test((
        INPUT,
        ":lang rust<ret>3mrm[",
        r#"\
fn foo() {
    if let Some(_) = None [
        testing!("f#[|o]#o)");
    ]
}
"#,
    ))
    .await?;

    test((
        INPUT,
        ":lang rust<ret>2mrm{",
        r#"\
fn foo() {
    if let Some(_) = None {
        testing!{"f#[|o]#o)"};
    }
}
"#,
    ))
    .await?;

    test((
        indoc! {"\
            #[a
            b
            c
            d
            e|]#
            f
            "},
        "s\\n<ret>r,",
        "a#(,|)#b#(,|)#c#(,|)#d#[,|]#e\nf\n",
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_play_within_macro_record() -> anyhow::Result<()> {
    // <https://github.com/helix-editor/helix/issues/12697>
    //
    // * `"aQihello<esc>Q` record a macro to register 'a' which inserts "hello"
    // * `Q"aq<space>world<esc>Q` record a macro to the default macro register which plays the
    //   macro in register 'a' and then inserts " world"
    // * `%d` clear the buffer
    // * `q` replay the macro in the default macro register
    // * `i<ret>` add a newline at the end
    //
    // The inner macro in register 'a' should replay within the outer macro exactly once to insert
    // "hello world".
    test((
        indoc! {"\
            #[|]#
        "},
        r#""aQihello<esc>QQ"aqi<space>world<esc>Q%dqi<ret>"#,
        indoc! {"\
            hello world
            #[|]#"},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn global_search_with_multibyte_chars() -> anyhow::Result<()> {
    // Assert that `term::commands::global_search` handles multibyte characters correctly.
    test((
        indoc! {"\
            // Hello world!
            // #[|
            ]#
            "},
        // start global search
        " /«十分に長い マルチバイトキャラクター列» で検索<ret><esc>",
        indoc! {"\
            // Hello world!
            // #[|
            ]#
            "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn align_selections_with_varying_columns() -> anyhow::Result<()> {
    test((
        indoc! {r"
            #[|]#I    I  II I
            IIIIIIIII
            IIIII
            IIIIIIIII
        "},
        r"%sI<ret>&gg",
        indoc! {r"
            #[I|]#    I  II I
            I    I  II IIIII
            I    I  II I
            I    I  II IIIII
        "},
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn file_navigation_decodes_file_urls_and_preserves_native_paths() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("space # and ünicode.txt");
    std::fs::write(&path, "decoded target\n")?;
    let url = stdx::Url::from_file_path(&path).unwrap();
    for target in [
        url.to_string(),
        format!("{url}#line-1"),
        path.to_string_lossy().into_owned(),
    ] {
        let mut app = AppBuilder::new()
            .with_input_text(format!("#[{target}|]#\n"))
            .build()?;
        test_key_sequence(
            &mut app,
            Some("gf"),
            Some(&|app| {
                let doc = doc!(app.editor);
                assert_eq!(doc.path(), Some(stdx::path::canonicalize(&path).as_path()));
                assert_eq!(doc.text(), "decoded target\n");
            }),
            false,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn native_file_navigation_opens_binary_documents_in_the_editor() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("target.pdf");
    std::fs::write(&path, b"%PDF-1.7 binary fixture")?;
    let mut app = AppBuilder::new()
        .with_input_text(format!("#[{}|]#\n", path.display()))
        .build()?;
    test_key_sequence(
        &mut app,
        Some("gf"),
        Some(&|app| {
            let doc = doc!(app.editor);
            assert_eq!(doc.path(), Some(stdx::path::canonicalize(&path).as_path()));
            assert!(doc.is_binary());
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_replay_clears_pending_count() -> anyhow::Result<()> {
    // <https://github.com/helix-editor/helix/issues/15125>
    let mut app = helpers::AppBuilder::new().build()?;

    test_key_sequence(
        &mut app,
        Some("Q123456Qq"),
        Some(&|app| assert_eq!(None, app.interaction.count)),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn macro_replay_isolates_repeated_iterations() -> anyhow::Result<()> {
    test(("#[a|]#bcde", "Ql2Qgh2q", "ab#[c|]#de\n")).await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn nested_macro_can_supply_count_to_outer_macro() -> anyhow::Result<()> {
    test(("#[o|]#ne two", r#""bQ2Q"aQ"bqlQgh"aq"#, "on#[e|]# two\n")).await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_move_selection_block_ending_in_empty_line_down() -> anyhow::Result<()> {
    test((
        "\nblock_1-line_1\nblock_1-line_2\n#[|]#block_1-line_3\nblock_1-line_4\nblock_1-line_5\n\n\
         block_2-line_1\nblock_2-line_2\nblock_2-line_3\nblock_2-line_4\nblock_2-line_5\n\n",
        "mipx<C-j><C-j><C-j><C-j><C-j><C-j>",
        "\nblock_2-line_1\nblock_2-line_2\nblock_2-line_3\nblock_2-line_4\nblock_2-line_5\n\n\
         #[block_1-line_1\nblock_1-line_2\nblock_1-line_3\nblock_1-line_4\nblock_1-line_5\n\n|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn move_lines_counts_and_history() -> anyhow::Result<()> {
    for (input, keys, expected) in [
        ("#[|a]#\nb\nc\nd", "2<C-j>", "b\nc\n#[|a]#\nd"),
        ("a\nb\nc\n#[|d]#", "2<C-k>", "a\n#[|d]#\nb\nc"),
        ("#[|a]#\nb\nc", "99<C-j>", "b\nc\n#[|a]#"),
        ("a\nb\n#[|c]#", "99<C-k>", "#[|c]#\na\nb"),
        ("#[|a]#\nb\nc\nd", "2<C-j>u", "#[|a]#\nb\nc\nd"),
        ("#[|a]#\nb\nc\nd", "2<C-j>u<U>", "b\nc\n#[|a]#\nd"),
        ("#[|a]#\nb\nc\nd", "v2<C-j>", "b\nc\n#[|a]#\nd"),
    ] {
        test((input, keys, expected, LineFeedHandling::AsIs)).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_commands_protect_unsaved_edits_unless_forced() -> anyhow::Result<()> {
    for (reload, force, all) in [
        ("reload", "reload!", false),
        ("rl", "rl!", false),
        ("reload-all", "reload-all!", true),
        ("rla", "rla!", true),
    ] {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("modified.txt");
        let clean_path = directory.path().join("clean.txt");
        std::fs::write(&path, "original\n")?;
        std::fs::write(&clean_path, "clean\n")?;
        let mut app = AppBuilder::new().with_file(&path, None).build()?;
        let id = view::current_ref!(app.editor).1.id();
        let clean = app.editor.open(&clean_path, view::editor::Action::Load)?;
        helpers::keys(&mut app, "iunsaved <esc>").await?;
        std::fs::write(&path, "updated\n")?;
        std::fs::write(&clean_path, "clean updated\n")?;

        helpers::keys(&mut app, &format!(":{reload}<ret>")).await?;
        assert_eq!(
            app.editor.document(id).unwrap().text(),
            "unsaved original\n"
        );
        assert!(app.editor.document(id).unwrap().is_modified());
        assert!(app.editor.is_err());
        assert_eq!(
            app.editor.document(clean).unwrap().text(),
            if all { "clean updated\n" } else { "clean\n" }
        );

        // Typing and canceling a force command must not discard edits.
        helpers::keys(&mut app, &format!(":{force}<esc>")).await?;
        assert_eq!(
            app.editor.document(id).unwrap().text(),
            "unsaved original\n"
        );
        helpers::keys(&mut app, &format!(":{force}<ret>")).await?;
        assert_eq!(app.editor.document(id).unwrap().text(), "updated\n");
        assert!(!app.editor.document(id).unwrap().is_modified());
        assert!(app.close().await.is_empty());
    }
    Ok(())
}
