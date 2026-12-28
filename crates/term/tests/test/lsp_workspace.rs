use lsp_client::UriExt as _;
use std::{path::Path, time::Duration};

use anyhow::Context as _;
use editor_config::WatchConfig;
use lsp_client::{jsonrpc::ErrorCode, lsp};
use serde_json::{json, Value};
use view::current;

use super::helpers::lsp::Fixture;

async fn logged(path: &Path, predicate: impl Fn(&Value) -> bool) -> anyhow::Result<Vec<Value>> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let messages: Vec<Value> = std::fs::read_to_string(path)?
                .split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
            if messages.iter().any(&predicate) {
                return anyhow::Ok(messages);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?
}

fn file_changed(editor: &mut view::Editor, path: &Path) {
    use view::file_watcher::{CanonicalPathBuf, Event, EventType, Events};
    let path = stdx::path::canonicalize_existing(path);
    editor.handle_file_events(&Events::from(vec![Event {
        path: CanonicalPathBuf::assert_canonicalized(&path),
        ty: EventType::Modified,
    }]));
}

fn edit(f: &Fixture, version: i32, text: &str) -> Value {
    json!({"textDocument": {"uri": f.uri().to_url().unwrap(), "version": version},
        "edits": [{"range": {"start": {"line": 0, "character": 3},
            "end": {"line": 0, "character": 11}}, "newText": text}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_preserves_order_sections_nulls_and_server_scope() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::with_config(dir.path(), &["alpha", "beta"], |name| {
        (name == "alpha")
            .then(|| "{ nested = { enabled = false, value = 42 }, list = [1, 2] }".into())
    })?;
    f.initialize().await?;
    let params = serde_json::from_value(json!({"items": [
        {}, {"section": ""}, {"section": "nested.value"},
        {"section": "nested.enabled", "scopeUri": "file:///elsewhere"},
        {"section": "missing"}, {"section": "nested.value.child"},
        {"section": "list"}, {"section": "nested.value"}
    ]}))?;
    let config = json!({"nested": {"enabled": false, "value": 42}, "list": [1, 2]});
    assert_eq!(
        json!(f
            .app
            .editor
            .language_server_by_id(f.server("alpha"))
            .unwrap()
            .configuration(&params)),
        json!([config, config, 42, false, null, null, [1, 2], 42])
    );
    assert_eq!(
        json!(f
            .app
            .editor
            .language_server_by_id(f.server("beta"))
            .unwrap()
            .configuration(&params)),
        json!([null, null, null, null, null, null, null, null])
    );
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn workspace_edits_validate_server_use_utf16_and_report_partial_failure() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), &["alpha"])?;
    let id = f.server("alpha");
    let request = |id: &str, edit: Value| {
        serde_json::from_value(json!({
            "jsonrpc": "2.0", "id": id, "method": "workspace/applyEdit", "params": {"edit": edit}
        }))
        .unwrap()
    };
    let edit_params = json!({
        "documentChanges": [edit(&f, 0, "updated!")],
        "changes": { (f.uri().to_url().unwrap().as_str()): [{
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
            "newText": "ignored"
        }] }
    });
    f.app
        .handle_language_server_message(request("pending", edit_params.clone()), id)
        .await;
    assert_eq!(current!(f.app.editor).1.text(), "😀 original\n");
    f.initialize().await?;

    f.app
        .handle_language_server_message(request("apply", edit_params), id)
        .await;
    let records = logged(&f.logs[0], |record| record["id"] == "apply").await?;
    let reply = |id| records.iter().find(|record| record["id"] == id).unwrap();
    let error: lsp_client::jsonrpc::Error =
        serde_json::from_value(reply("pending")["error"].clone())?;
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    let response: lsp::ApplyWorkspaceEditResponse =
        serde_json::from_value(reply("apply")["result"].clone())?;
    assert!(response.applied);
    assert_eq!(response.failure_reason, None);
    assert_eq!(response.failed_change, None);

    let (view, doc) = current!(f.app.editor);
    assert_eq!(doc.text(), "😀 updated!\n");
    assert!(view::editing::undo(doc, view.id));
    assert_eq!(doc.text(), "😀 original\n");
    let version = doc.version();
    // Keep the first edit when the second is stale.
    let edits =
        json!({"documentChanges": [edit(&f, version, "retained"), edit(&f, version, "stale!!!")]});
    f.app
        .handle_language_server_message(request("partial", edits), id)
        .await;
    let records = logged(&f.logs[0], |record| record["id"] == "partial").await?;
    let reply = records
        .iter()
        .find(|record| record["id"] == "partial")
        .unwrap();
    let response: lsp::ApplyWorkspaceEditResponse =
        serde_json::from_value(reply["result"].clone())?;
    assert!(!response.applied);
    assert_eq!(response.failed_change, Some(1));
    let rejection = view::editing::EditError::DocumentChanged {
        expected: version,
        actual: current!(f.app.editor).1.version(),
    };
    assert_eq!(response.failure_reason, Some(rejection.to_string()));
    assert_eq!(current!(f.app.editor).1.text(), "😀 retained\n");

    f.app.editor.handle_language_server_exit(id);
    let version = current!(f.app.editor).1.version();
    let edits = json!({"documentChanges": [edit(&f, version, "ignored!")]});
    f.app
        .handle_language_server_message(request("removed-server", edits), id)
        .await;
    assert_eq!(current!(f.app.editor).1.text(), "😀 retained\n");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

fn registration(id: &str, watchers: Value) -> Value {
    json!({"id": id, "method": "workspace/didChangeWatchedFiles", "registerOptions": {"watchers": watchers}})
}

#[tokio::test(flavor = "multi_thread")]
async fn registrations_add_relative_roots_and_unregister_only_the_named_server_interest(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let uri_root = tempfile::tempdir()?;
    let folder_root = tempfile::tempdir()?;
    let uri_path = uri_root.path().canonicalize()?;
    let folder_path = folder_root.path().canonicalize()?;
    let uri = lsp::Url::from_directory_path(&uri_path).unwrap();
    let folder = lsp::Url::from_directory_path(&folder_path).unwrap();
    let mut f = Fixture::new(dir.path(), &["alpha", "beta"])?;
    f.initialize().await?;
    f.app.editor.file_watcher.reload(
        &WatchConfig {
            enable: true,
            hidden: false,
            max_depth: Some(1),
            ..WatchConfig::default()
        },
        &workspace::ResolvedWorkspace::current(),
    );
    let alpha = f.server("alpha");
    let beta = f.server("beta");
    let watches = json!([
        {"globPattern": {"baseUri": uri, "pattern": "*.watched"}, "kind": 2},
        {"globPattern": {"baseUri": {"uri": folder, "name": "other"}, "pattern": "*.watched"}, "kind": 2}
    ]);
    for server in [alpha, beta] {
        f.app.editor.register_language_server_capabilities(server, serde_json::from_value(json!({"registrations": [
            {"id": "unsupported", "method": "textDocument/hover"},
            {"id": "absent", "method": "workspace/didChangeWatchedFiles"},
            {"id": "malformed", "method": "workspace/didChangeWatchedFiles", "registerOptions": {"watchers": false}},
            registration("shared-id", watches.clone()),
            registration("barrier", json!([{"globPattern": {"baseUri": uri, "pattern": "*.barrier"}}]))
        ]}))?);
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        while !f
            .app
            .editor
            .file_watcher
            .is_watching(&uri_path.join("first.watched"))
            || !f
                .app
                .editor
                .file_watcher
                .is_watching(&folder_path.join("second.watched"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    file_changed(&mut f.app.editor, &uri_path.join("first.watched"));
    file_changed(&mut f.app.editor, &folder_path.join("second.watched"));
    let second = lsp::Url::from_file_path(folder_path.join("second.watched")).unwrap();
    for log in &f.logs {
        logged(log, |m| m["params"]["changes"][0]["uri"] == second.as_str()).await?;
    }
    f.app.editor.unregister_language_server_capabilities(
        alpha,
        serde_json::from_value(json!({"unregisterations": [
            {"id": "shared-id", "method": "workspace/didChangeWatchedFiles"},
            {"id": "unsupported", "method": "textDocument/hover"}
        ]}))?,
    );
    assert!(f
        .app
        .editor
        .file_watcher
        .is_watching(&folder_path.join("still-owned.watched")));
    file_changed(&mut f.app.editor, &uri_path.join("after.watched"));
    file_changed(&mut f.app.editor, &uri_path.join("done.barrier"));
    let after = lsp::Url::from_file_path(uri_path.join("after.watched")).unwrap();
    let barrier = lsp::Url::from_file_path(uri_path.join("done.barrier")).unwrap();
    // FIFO delivery to the same server makes the barrier a deterministic absence check.
    let alpha_log = logged(&f.logs[0], |m| {
        m["params"]["changes"][0]["uri"] == barrier.as_str()
    })
    .await?;
    assert!(!alpha_log
        .iter()
        .any(|m| m["params"]["changes"][0]["uri"] == after.as_str()));
    logged(&f.logs[1], |m| {
        m["params"]["changes"][0]["uri"] == after.as_str()
    })
    .await?;
    // Replacing beta's registration releases the folder's last owner. The URI
    // root remains demanded by the barrier registrations on both servers.
    f.app.editor.register_language_server_capabilities(
        beta,
        serde_json::from_value(json!({
            "registrations": [registration("shared-id", json!([{"globPattern": "**/*.watched"}]))]
        }))?,
    );
    assert!(!f
        .app
        .editor
        .file_watcher
        .is_watching(&folder_path.join("released.watched")));
    tokio::time::timeout(Duration::from_secs(10), async {
        while !f
            .app
            .editor
            .file_watcher
            .is_watching(&uri_path.join("retained.barrier"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    // Reacquire a root owned only by beta, then stop beta through shared cleanup.
    f.app.editor.register_language_server_capabilities(beta, serde_json::from_value(json!({
        "registrations": [registration("shared-id", json!([{"globPattern": {"baseUri": folder, "pattern": "*.watched"}}]))]
    }))?);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !f
            .app
            .editor
            .file_watcher
            .is_watching(&folder_path.join("reacquired.watched"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    let document = current!(f.app.editor).1.id();
    f.app.editor.stop_language_servers(document, &["beta"])?;
    assert!(!f
        .app
        .editor
        .file_watcher
        .is_watching(&folder_path.join("stopped.watched")));
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_adapter_preserves_typed_results_errors_and_null_acknowledgements(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), &["alpha"])?;
    f.initialize().await?;
    let server = f.server("alpha");
    let folders = json!(&*f
        .app
        .editor
        .language_server_by_id(server)
        .unwrap()
        .workspace_folders());
    let invalid_edit = json!({"edit": {"documentChanges": [edit(&f, 100, "stale!!!")]}});
    let rejection = view::editing::EditError::DocumentChanged {
        expected: 100,
        actual: current!(f.app.editor).1.version(),
    };
    let cases = [
        (
            "workspace/configuration",
            json!({"items": [{"section": "lifecycle"}, {"section": "missing"}]}),
            json!(["alpha", null]),
        ),
        ("workspace/workspaceFolders", Value::Null, folders),
        (
            "workspace/applyEdit",
            invalid_edit,
            json!({"applied": false, "failureReason": rejection.to_string(), "failedChange": 0}),
        ),
        (
            "client/registerCapability",
            json!({"registrations": [{"id": "ignored", "method": "textDocument/hover"}]}),
            Value::Null,
        ),
        (
            "client/unregisterCapability",
            json!({"unregisterations": [{"id": "ignored", "method": "textDocument/hover"}]}),
            Value::Null,
        ),
        ("workspace/diagnostic/refresh", Value::Null, Value::Null),
    ];
    for (index, (method, params, expected)) in cases.into_iter().enumerate() {
        let id = format!("workspace-{index}");
        let call = serde_json::from_value(
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )?;
        f.app.handle_language_server_message(call, server).await;
        let messages = logged(&f.logs[0], |m| m["id"] == id).await?;
        let reply = messages.iter().find(|m| m["id"] == id).unwrap();
        assert_eq!(reply.get("result"), Some(&expected), "{method}: {reply}");
        assert!(reply.get("error").is_none());
    }
    let call = serde_json::from_value(
        json!({"jsonrpc": "2.0", "id": "malformed", "method": "workspace/applyEdit", "params": {}}),
    )?;
    f.app.handle_language_server_message(call, server).await;
    let messages = logged(&f.logs[0], |m| m["id"] == "malformed").await?;
    let reply = messages.iter().find(|m| m["id"] == "malformed").unwrap();
    assert_eq!(reply["error"]["code"], -32700);
    assert!(reply.get("result").is_none());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn native_and_batched_file_changes_only_reach_the_owning_editors_servers(
) -> anyhow::Result<()> {
    use super::helpers::run_event_loop_until_idle;
    use view::file_watcher::{CanonicalPathBuf, Event, EventType, Events};

    let first_dir = tempfile::tempdir()?;
    let second_dir = tempfile::tempdir()?;
    let watched_dir = tempfile::tempdir()?;
    let root = watched_dir.path().canonicalize()?;
    let mut first = Fixture::new(first_dir.path(), &["alpha"])?;
    let mut second = Fixture::new(second_dir.path(), &["alpha"])?;
    for fixture in [&mut first, &mut second] {
        fixture.initialize().await?;
        fixture.app.editor.register_language_server_capabilities(
            fixture.server("alpha"),
            serde_json::from_value(json!({"registrations": [
                registration("first", json!([{"globPattern": "**/*.watched"}])),
                registration("overlapping", json!([{"globPattern": "**/*.watched"}])),
                registration("barrier", json!([{"globPattern": "**/*.barrier"}]))
            ]}))?,
        );
    }
    // Only the first editor watches this root. Both servers are interested in it.
    first.app.editor.file_watcher.reload(
        &WatchConfig::default(),
        &workspace::ResolvedWorkspace::current(),
    );
    first.app.editor.file_watcher.add_root(&root);
    let native = root.join("native.watched");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !first.app.editor.file_watcher.is_watching(&native) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .context("native watch root did not become ready")?;
    std::fs::write(&native, "native change\n")?;
    let native_uri = lsp::Url::from_file_path(&native).unwrap();
    // The server can log a notification after the editor has gone idle. Poll
    // that acknowledgement independently so it can finish even when no more
    // editor events arrive to wake an already-consumed idle timer.
    let mut input = first.app.event_stream();
    tokio::select! {
        result = logged(&first.logs[0], |message| {
            message["params"]["changes"]
                .as_array()
                .is_some_and(|changes| {
                    changes.iter().any(|change| change["uri"] == native_uri.as_str())
                })
        }) => {
            result.context("native file change did not reach its owning language server")?;
        }
        result = first.app.event_loop(&mut input) => {
            result?;
            anyhow::bail!("editor exited before delivering the native file change");
        }
    }
    first.app.editor.file_watcher.reload(
        &WatchConfig {
            enable: false,
            ..Default::default()
        },
        &workspace::ResolvedWorkspace::current(),
    );
    first.app.editor.reset_idle_timer();
    run_event_loop_until_idle(&mut first.app).await;
    second.app.editor.reset_idle_timer();
    run_event_loop_until_idle(&mut second.app).await;

    // The second editor gets one explicit batch. Preserve kinds and ordering,
    // deduplicate overlapping registrations, and omit native temporary-file events.
    let batch = root.join("batch.watched");
    let batch_uri = lsp::Url::from_file_path(&batch).unwrap();
    second.app.editor.handle_file_events(&Events::from(
        [
            EventType::Create,
            EventType::Modified,
            EventType::Modified,
            EventType::Tempfile,
            EventType::Delete,
        ]
        .map(|ty| Event {
            path: CanonicalPathBuf::assert_canonicalized(&batch),
            ty,
        })
        .to_vec(),
    ));
    let barrier = root.join("done.barrier");
    let barrier_uri = lsp::Url::from_file_path(&barrier).unwrap();
    for fixture in [&mut first, &mut second] {
        file_changed(&mut fixture.app.editor, &barrier);
    }
    let mut changes_by_editor = Vec::new();
    for fixture in [&first, &second] {
        let messages = logged(&fixture.logs[0], |message| {
            message["params"]["changes"][0]["uri"] == barrier_uri.as_str()
        })
        .await?;
        let changes: Vec<Value> = messages
            .iter()
            .filter(|message| message["method"] == "workspace/didChangeWatchedFiles")
            .flat_map(|message| {
                message["params"]["changes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned()
            })
            .collect();
        changes_by_editor.push(changes);
    }
    assert!(changes_by_editor[0]
        .iter()
        .any(|change| change["uri"] == native_uri.as_str()));
    assert!(!changes_by_editor[0]
        .iter()
        .any(|change| change["uri"] == batch_uri.as_str()));
    assert!(!changes_by_editor[1]
        .iter()
        .any(|change| change["uri"] == native_uri.as_str()));
    let batch_changes: Vec<_> = changes_by_editor[1]
        .iter()
        .filter(|change| change["uri"] == batch_uri.as_str())
        .map(|change| change["type"].clone())
        .collect();
    assert_eq!(batch_changes, [json!(1), json!(2), json!(3)]);
    assert!(first.app.close().await.is_empty());
    assert!(second.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_notifications_follow_the_explicit_or_automatic_change_source() -> anyhow::Result<()>
{
    use view::{
        features::auto_reload,
        file_watcher::{CanonicalPathBuf, Event, EventType, Events},
    };

    for source in [
        "explicit",
        "watched",
        "event",
        "poll",
        "confirmed",
        "failed",
    ] {
        let dir = tempfile::tempdir()?;
        let mut f = Fixture::new(dir.path(), &["alpha"])?;
        f.initialize().await?;
        let doc = view::current_ref!(f.app.editor).1;
        let id = doc.id();
        let path = stdx::path::canonicalize_existing(doc.path().unwrap());
        let uri = lsp::Url::from_file_path(&path).unwrap();
        let modified = doc.last_saved_time() + Duration::from_secs(2);
        let mut config = (*f.app.editor.config()).clone();
        config.files.reload.enable = true;
        config.files.reload.prompt_if_modified = true;
        config.files.reload.poll.enable = false;
        f.app
            .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
        f.app.editor.register_language_server_capabilities(
            f.server("alpha"),
            serde_json::from_value(json!({
                "registrations": [registration("reload", json!([{"globPattern": "**"}]))]
            }))?,
        );
        if source == "watched" {
            f.app.editor.file_watcher.reload(
                &WatchConfig {
                    enable: true,
                    ..Default::default()
                },
                &workspace::ResolvedWorkspace::current(),
            );
            f.app.editor.file_watcher.add_root(path.parent().unwrap());
            tokio::time::timeout(Duration::from_secs(10), async {
                while !f.app.editor.file_watcher.is_watching(&path) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await?;
            // An unchanged explicit reload relies on native coverage and must not
            // manufacture another file event.
        } else if source == "failed" {
            std::fs::remove_file(&path)?;
        } else {
            if source == "confirmed" {
                let (view, doc) = view::current!(f.app.editor);
                let transaction = editor_core::Transaction::insert(
                    doc.text(),
                    doc.selection(view.id),
                    "unsaved ".into(),
                );
                view::editing::apply(doc, &transaction, view.id)?;
            }
            std::fs::write(&path, "changed on disk\n")?;
            std::fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(modified)?;
        }
        match source {
            "explicit" | "watched" => f.app.editor.reload_document(id)?,
            "failed" => assert!(f.app.editor.reload_document(id).is_err()),
            "event" => f.app.editor.handle_file_events(&Events::from(vec![Event {
                path: CanonicalPathBuf::assert_canonicalized(&path),
                ty: EventType::Modified,
            }])),
            "poll" | "confirmed" => {
                auto_reload::check_unwatched(&mut f.app.editor);
                if source == "confirmed" {
                    let request = auto_reload::next_reload_request(&mut f.app.editor)
                        .expect("modified document requires confirmation");
                    auto_reload::resolve_reload(
                        &mut f.app.editor,
                        request,
                        auto_reload::ReloadDecision::Reload,
                    );
                }
            }
            _ => unreachable!(),
        }
        let expected = if matches!(source, "watched" | "failed") {
            0
        } else {
            1
        };
        if expected == 1 {
            assert_eq!(
                f.app.editor.document(id).unwrap().text(),
                "changed on disk\n",
                "{source}"
            );
        }
        // File events share one FIFO queue. Observing a distinct trailing path
        // proves all reload notifications have been processed without sleeps.
        let barrier = path.parent().unwrap().join("done.barrier");
        let barrier_uri = lsp::Url::from_file_path(&barrier).unwrap();
        f.app.editor.handle_file_events(&Events::from(vec![Event {
            path: CanonicalPathBuf::assert_canonicalized(&barrier),
            ty: EventType::Modified,
        }]));
        let messages = logged(&f.logs[0], |message| {
            message["params"]["changes"][0]["uri"] == barrier_uri.as_str()
        })
        .await?;
        let count = messages
            .iter()
            .filter(|message| message["method"] == "workspace/didChangeWatchedFiles")
            .flat_map(|message| message["params"]["changes"].as_array().unwrap())
            .filter(|change| change["uri"] == uri.as_str())
            .count();
        assert_eq!(count, expected, "{source}");
        assert!(f.app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn pending_roots_stay_separate_and_ready_clients_adopt_without_duplicate_opens(
) -> anyhow::Result<()> {
    use super::helpers::{
        self,
        lsp::{Gate, ServerConfig},
    };
    use language_config::LanguageServerFeature;
    use view::{current_ref, editor::Action};
    let Some(root) = helpers::isolation::workspace(
        "test::lsp_workspace::pending_roots_stay_separate_and_ready_clients_adopt_without_duplicate_opens",
    )? else { return Ok(()); };
    for notifications in [true, false] {
        let case = root
            .join("workspace")
            .join(if notifications { "notifying" } else { "quiet" });
        let roots = [case.join("first"), case.join("second"), case.join("third")];
        for root in &roots {
            std::fs::create_dir_all(root)?;
            std::fs::write(root.join(".lsp-root"), "")?;
        }
        let paths = [
            roots[0].join("first.workspace-test"),
            roots[0].join("same.workspace-test"),
            roots[1].join("second.workspace-test"),
            roots[2].join("third.workspace-test"),
        ];
        for path in &paths {
            std::fs::write(path, "😀 original\n")?;
        }
        let gate = Gate::new(case.join("initialize-ready"));
        let mut server = ServerConfig::new("alpha")
            .arg("--workspace-folders")
            .arg("--request-log")
            .arg("lsp.jsonl")
            .initialize_gate(&gate);
        if !notifications {
            server = server.arg("--no-workspace-notifications");
        }
        let loader = helpers::test_syntax_loader(Some(format!(
            r#"
{}
[[language]]
name = "workspace-test"
scope = "source.workspace-test"
file-types = ["workspace-test"]
roots = [".lsp-root"]
language-servers = [
    {{ name = "alpha", only-features = ["document-symbols"] }},
    {{ name = "alpha", only-features = ["document-colors"] }},
    {{ name = "alpha", only-features = ["document-symbols", "document-colors"] }},
]
"#,
            server.toml()
        )));
        let mut config = helpers::test_config();
        config.editor.lsp.enable = true;
        let mut app = helpers::AppBuilder::new()
            .with_config(config)
            .with_lang_loader(loader)
            .build()?;
        let document = app.editor.open(&paths[0], Action::Replace)?;
        let first = app.editor.language_servers().next().unwrap().id();
        let client = app.editor.language_server_by_id(first).unwrap();
        assert!(client.try_add_workspace(
            &roots[0],
            Some(lsp::Url::from_directory_path(&roots[0]).unwrap()),
            true
        ));
        assert!(!client.try_add_workspace(
            &roots[2],
            Some(lsp::Url::from_directory_path(&roots[2]).unwrap()),
            true
        ));
        app.editor.open(&paths[1], Action::Replace)?;
        assert_eq!(app.editor.language_servers().count(), 1);
        app.editor.open(&paths[2], Action::Replace)?;
        assert_eq!(app.editor.language_servers().count(), 2);
        let second = app
            .editor
            .language_servers()
            .find(|client| client.root_path() == roots[1])
            .unwrap()
            .id();
        assert_ne!(first, second);
        gate.release()?;
        helpers::lsp::initialize(&mut app, 2).await?;
        app.editor.open(&paths[3], Action::Replace)?;
        assert_eq!(app.editor.language_servers().count(), 2);
        assert!(current_ref!(app.editor)
            .1
            .language_servers()
            .all(|client| client.id() == first));
        let doc = app.editor.document(document).unwrap();
        assert_eq!(
            doc.language_servers()
                .map(|client| client.id())
                .collect::<Vec<_>>(),
            [first, first, first]
        );
        for feature in [
            LanguageServerFeature::DocumentSymbols,
            LanguageServerFeature::DocumentColors,
        ] {
            assert_eq!(doc.language_servers_with_feature(feature).count(), 1);
        }
        let (view, doc) = current!(app.editor);
        let edited = doc.id();
        let transaction =
            editor_core::Transaction::insert(doc.text(), doc.selection(view.id), "changed ".into());
        view::editing::apply(doc, &transaction, view.id).unwrap();
        assert!(app.editor.close_document(edited, true).is_ok());
        for (id, server_root, expected_paths) in [
            (first, &roots[0], vec![&paths[0], &paths[1], &paths[3]]),
            (second, &roots[1], vec![&paths[2]]),
        ] {
            let client = app.editor.language_server_by_id(id).unwrap();
            client.shutdown().await?; // Barrier includes all preceding workspace/open messages.
            let messages = helpers::lsp::read_log(&server_root.join("lsp.jsonl"))?;
            let mut opened = messages
                .iter()
                .filter(|m| m["method"] == "textDocument/didOpen")
                .map(|m| {
                    m["params"]["textDocument"]["uri"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>();
            let mut expected = expected_paths
                .into_iter()
                .map(|path| lsp::Url::from_file_path(path).unwrap().to_string())
                .collect::<Vec<_>>();
            opened.sort();
            expected.sort();
            assert_eq!(opened, expected);
            assert_eq!(
                messages
                    .iter()
                    .filter(|m| m["method"] == "workspace/didChangeWorkspaceFolders")
                    .count(),
                usize::from(id == first && notifications)
            );
            for method in ["textDocument/didChange", "textDocument/didClose"] {
                assert_eq!(
                    messages.iter().filter(|m| m["method"] == method).count(),
                    usize::from(id == first),
                    "{method}"
                );
            }
            assert_eq!(
                client.workspace_folders().len(),
                if id == first { 2 } else { 1 }
            );
        }
        app.editor.stop_language_servers(document, &["alpha"])?;
        assert_eq!(app.editor.language_servers().count(), 0);
        assert!(app
            .editor
            .documents()
            .all(|doc| doc.language_servers().next().is_none()));
        assert!(app.close().await.is_empty());
    }
    Ok(())
}
