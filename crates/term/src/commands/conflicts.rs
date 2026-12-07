//! Commands for conflict navigation, inspection, and undoable buffer resolution.

use anyhow::{bail, Result};
use command_line::Args;

use crate::compositor;
#[cfg(feature = "git")]
use crate::job::Callback;

pub(super) fn next(cx: &mut super::Context) {
    navigate_key(cx, true);
}

pub(super) fn previous(cx: &mut super::Context) {
    navigate_key(cx, false);
}

fn navigate_key(cx: &mut super::Context, forward: bool) {
    match navigate_and_align(cx.editor, forward, cx.count()) {
        Ok(callback) => cx.callback.push(callback),
        Err(error) => cx.editor.set_error(|| error.to_string()),
    }
}

pub(super) fn navigate(cx: &mut compositor::Context, args: Args) -> Result<compositor::Callback> {
    let forward = match args.first() {
        None | Some("next") => true,
        Some("previous") => false,
        _ => bail!("Expected next or previous"),
    };
    navigate_and_align(cx.editor, forward, 1)
}

fn navigate_and_align(
    editor: &mut view::Editor,
    forward: bool,
    count: usize,
) -> Result<compositor::Callback> {
    view::features::conflicts::navigate(editor, forward, count)?;
    let (view, doc) = view::current_ref!(editor);
    let (view_id, doc_id, version) = (view.id, doc.id(), doc.version());
    let selection = doc.selection(view_id).clone();
    // Align after the key handler applies scroll padding. A later command in
    // the same binding may have changed the selection or switched buffers.
    Ok(Box::new(move |_, cx| {
        if cx.editor.tree.focus() != view_id {
            return;
        }
        let Some(view) = cx.editor.tree.try_get(view_id) else {
            return;
        };
        let Some(doc) = cx.editor.documents.get_mut(&doc_id) else {
            return;
        };
        if view.document_id() == doc_id
            && doc.version() == version
            && doc.try_selection(view_id) == Some(&selection)
        {
            view::align_view(doc, view, view::Align::Top);
        }
    }))
}

pub(super) fn resolve(cx: &mut compositor::Context, args: Args) -> Result<()> {
    use vcs::conflict::Resolution;
    let choice = match args.first() {
        Some("current") => Some(Resolution::Current),
        Some("incoming") => Some(Resolution::Incoming),
        Some("base") => Some(Resolution::Base),
        Some("both") => Some(Resolution::Both),
        Some("cursor") => None,
        _ => bail!("Expected current, incoming, base, both, or cursor"),
    };
    view::features::conflicts::resolve(cx.editor, choice)?;

    Ok(())
}

pub(super) fn source(cx: &mut compositor::Context, args: Args) -> Result<()> {
    #[cfg(not(feature = "git"))]
    {
        let _ = (cx, args);
        bail!("No Git support included in this build");
    }
    #[cfg(feature = "git")]
    {
        let side = match args.first() {
            Some(side @ ("base" | "current" | "incoming")) => side.to_owned(),
            _ => bail!("Expected base, current, or incoming"),
        };
        let (view, doc) = view::current_ref!(cx.editor);
        let path = doc
            .path()
            .ok_or_else(|| anyhow::anyhow!("Buffer has no file path"))?
            .to_owned();
        let workspace = doc.workspace_root().to_owned();
        let trusted = cx
            .editor
            .workspace_trust
            .query(&workspace, workspace::trust::TrustQuery::Git)
            .is_trusted();
        let (view_id, binding, doc_id, version, uri) = (
            view.id,
            view.binding_revision(),
            doc.id(),
            doc.version(),
            doc.uri(),
        );
        let encoding = doc.encoding();
        cx.jobs.callback(async move {
            let result = tokio::task::spawn_blocking(move || {
                vcs::conflict::read_source(&path, &side, trusted)
            })
            .await?;
            Ok(Callback::editor(move |editor| {
                if editor.tree.focus() != view_id
                    || editor.tree.try_get(view_id).is_none_or(|view| {
                        view.document_id() != doc_id || view.binding_revision() != binding
                    })
                    || editor.document(doc_id).is_none_or(|doc| {
                        doc.version() != version || doc.encoding() != encoding || doc.uri() != uri
                    })
                    || editor
                        .workspace_trust
                        .query(&workspace, workspace::trust::TrustQuery::Git)
                        .is_trusted()
                        != trusted
                {
                    return;
                }
                match result {
                    Ok((label, bytes)) => {
                        let (text, _, malformed) = encoding.decode(&bytes);
                        if malformed || text.contains('\0') {
                            editor.set_error(|| {
                                "Conflict source cannot be decoded with this file's encoding"
                            });
                            return;
                        }
                        view::features::conflicts::open_source(
                            editor,
                            format!("Conflict: {label}"),
                            editor_core::Rope::from(text.as_ref()),
                        );
                        editor.set_status(format!("Conflict source: {label}"));
                    }
                    Err(error) => editor.set_error(|| error.to_string()),
                }
            }))
        });
        Ok(())
    }
}
