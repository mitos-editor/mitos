use super::*;
use crate::{application::TestApplication, ui::picker::test::application};
use ::remote::call;
use editor_core::{Range, Selection};
use std::path::Path;
use tempfile::tempdir;
use view::editor::Action;

async fn request(app: &mut TestApplication, request: Request) -> Result<Response> {
    let dir = tempdir()?;
    let directory = dir.path().join("remote");
    let listener = Listener::bind(&directory, "work")?;
    let server = serve(listener, app.job_sender(), false);
    let mut input = futures_util::stream::pending();
    tokio::select! {
        result = call(&directory, "work", &request) => result,
        () = server => panic!("server stopped"),
        () = app.event_loop(&mut input) => panic!("editor exited"),
    }
}

fn location(path: &Path) -> Location {
    Location {
        path: path.into(),
        line: std::num::NonZeroUsize::new(2),
        column: std::num::NonZeroUsize::new(2),
    }
}

#[tokio::test]
async fn a_request_canceled_in_the_queue_does_not_change_the_editor() -> Result<()> {
    let mut app = application(false)?;
    let entries = vec![location(&stdx::path::canonicalize("loc.txt"))];
    {
        let pending = dispatch(app.job_sender(), Request::SetQuicklist { entries }, false);
        tokio::pin!(pending);
        assert!(futures_util::poll!(pending).is_pending());
    }
    let Response::Quicklist { entries, .. } = request(&mut app, Request::Quicklist {}).await?
    else {
        panic!()
    };
    assert!(entries.is_empty());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn open_reuses_unsaved_text_and_addresses_graphemes() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("a file.txt");
    std::fs::write(&path, "first\ne\u{301}nd\n")?;
    let mut app = application(false)?;
    let open = || Request::Open(location(&path));
    let Response::Opened(buffer) = request(&mut app, open()).await? else {
        panic!()
    };
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(
        doc.selection(view.id)
            .primary()
            .cursor(doc.text().slice(..)),
        8
    );
    app.editor.enter_insert_mode();
    app.editor.insert_char('!')?;
    assert!(request(&mut app, open()).await.is_err());
    app.editor.enter_normal_mode();
    let Response::Opened(reopened) = request(&mut app, open()).await? else {
        panic!()
    };
    assert_eq!(reopened.id, buffer.id);
    assert!(reopened.modified);
    assert_ne!(reopened.version, buffer.version);
    assert_eq!(
        current_ref!(app.editor).1.text().to_string(),
        "first\ne\u{301}!nd\n"
    );
    let Response::Buffers(buffers) = request(&mut app, Request::Buffers {}).await? else {
        panic!()
    };
    assert_eq!(buffers.len(), 1);
    assert!(buffers[0].current);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn selections_keep_direction_primary_index_and_explicit_text_permission() -> Result<()> {
    let mut app = application(false)?;
    app.editor.enter_insert_mode();
    for c in "αβ cd".chars() {
        app.editor.insert_char(c)?;
    }
    app.editor.enter_normal_mode();
    let (view, doc) = current!(app.editor);
    let ranges = [Range::new(2, 0), Range::new(3, 5)].into_iter().collect();
    doc.set_selection(view.id, Selection::new(ranges, 1));
    let Response::Selection {
        ranges, primary, ..
    } = request(&mut app, Request::Selection { text: false }).await?
    else {
        panic!()
    };
    assert_eq!(primary, 1);
    assert_eq!((ranges[0].anchor, ranges[0].head), (2, 0));
    assert!(ranges.iter().all(|range| range.text.is_none()));
    assert!(request(&mut app, Request::Selection { text: true })
        .await
        .is_err());
    let mut input = futures_util::stream::pending();
    let reply = tokio::select! {
        result = dispatch(app.job_sender(), Request::Selection { text: true }, true) => result?,
        () = app.event_loop(&mut input) => panic!("editor exited"),
    };
    let Response::Selection { ranges, .. } = reply else {
        panic!()
    };
    assert_eq!(ranges[0].text.as_deref(), Some("αβ"));
    assert_eq!(ranges[1].text.as_deref(), Some("cd"));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn quicklist_updates_are_atomic_and_jump_to_the_same_points_as_open() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("location.txt");
    std::fs::write(&path, "one\ne\u{301}nd\n")?;
    let mut app = application(false)?;
    request(
        &mut app,
        Request::SetQuicklist {
            entries: vec![location(&path)],
        },
    )
    .await?;
    let invalid = Location {
        line: None,
        ..location(&path)
    };
    assert!(request(
        &mut app,
        Request::SetQuicklist {
            entries: vec![location(&path), invalid]
        }
    )
    .await
    .is_err());
    let Response::Quicklist {
        current,
        entries,
        revision,
    } = request(&mut app, Request::Quicklist {}).await?
    else {
        panic!()
    };
    assert_eq!(current, None);
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].line, entries[0].column), (Some(2), Some(2)));
    let jump = || Request::JumpQuicklist { revision, index: 0 };
    request(&mut app, jump()).await?;
    assert_eq!(app.editor.quicklist.current(), Some(0));
    assert!(request(&mut app, jump()).await.is_err());
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(
        doc.selection(view.id)
            .primary()
            .cursor(doc.text().slice(..)),
        6
    );
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn quicklist_preserves_exact_selections_in_unnamed_buffers() -> Result<()> {
    let mut app = application(false)?;
    app.editor.enter_insert_mode();
    for c in "one two".chars() {
        app.editor.insert_char(c)?;
    }
    app.editor.enter_normal_mode();
    let id = current_ref!(app.editor).1.id();
    let selection = Selection::single(3, 0);
    app.editor.replace_quicklist(vec![QuicklistEntry {
        target: QuicklistTarget::Document(id),
        position: QuicklistPosition::Selection(selection.clone()),
    }]);
    let revision = app.editor.quicklist.revision();
    app.editor.new_file(Action::Replace);
    let jump = |index| Request::JumpQuicklist { revision, index };
    assert!(request(&mut app, jump(1)).await.is_err());
    assert_ne!(current_ref!(app.editor).1.id(), id);
    request(&mut app, jump(0)).await?;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(doc.id(), id);
    assert_eq!(doc.selection(view.id), &selection);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn diagnostics_include_unsaved_buffers_and_one_based_coordinates() -> Result<()> {
    let mut app = application(false)?;
    app.editor.enter_insert_mode();
    for c in "e\u{301}x".chars() {
        app.editor.insert_char(c)?;
    }
    app.editor.enter_normal_mode();
    let (_, doc) = current!(app.editor);
    doc.replace_diagnostics(
        [diagnostics::Diagnostic {
            range: diagnostics::Range { start: 2, end: 3 },
            ends_at_word: false,
            starts_at_word: false,
            zero_width: false,
            line: 0,
            message: "example".into(),
            severity: Some(diagnostics::Severity::Warning),
            code: None,
            provider: diagnostics::DiagnosticProvider::Spelling,
            tags: Vec::new(),
            source: None,
            data: None,
        }],
        &[],
        None,
    );
    let Response::Diagnostics(items) = request(&mut app, Request::Diagnostics {}).await? else {
        panic!()
    };
    assert_eq!(items.len(), 1);
    assert!(items[0].path.is_none());
    assert_eq!(items[0].severity, "warning");
    assert_eq!((items[0].line, items[0].column), (1, 2));
    assert_eq!((items[0].start, items[0].end), (2, 3));
    let diagnostic = &items[0];
    let focus = |version, offset| Request::Focus {
        buffer: diagnostic.buffer.clone(),
        version,
        offset: Some(offset),
    };
    app.editor.new_file(Action::Replace);
    let scratch = current_ref!(app.editor).1.id();
    assert!(request(&mut app, focus(None, 2)).await.is_err());
    assert!(request(&mut app, focus(Some(diagnostic.version + 1), 2))
        .await
        .is_err());
    assert!(request(&mut app, focus(Some(diagnostic.version), 900))
        .await
        .is_err());
    assert_eq!(current_ref!(app.editor).1.id(), scratch);
    request(&mut app, focus(Some(diagnostic.version), diagnostic.start)).await?;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(doc.id().to_string(), diagnostic.buffer);
    assert_eq!(
        doc.selection(view.id)
            .primary()
            .cursor(doc.text().slice(..)),
        2
    );
    assert!(app.close().await.is_empty());
    Ok(())
}
