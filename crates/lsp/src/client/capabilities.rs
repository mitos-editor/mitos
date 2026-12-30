//! Capabilities advertised to language servers during initialization.

use crate::{
    lsp::{self, CodeActionCapabilityResolveSupport, PositionEncodingKind},
    protocol::SYMBOL_KINDS,
};

pub(super) fn advertised(enable_snippets: bool) -> lsp::ClientCapabilities {
    lsp::ClientCapabilities {
        workspace: Some(workspace()),
        text_document: Some(text_document(enable_snippets)),
        window: Some(lsp::WindowClientCapabilities {
            show_message: Some(lsp::ShowMessageRequestClientCapabilities {
                message_action_item: Some(lsp::MessageActionItemCapabilities {
                    additional_properties_support: Some(true),
                }),
            }),
            work_done_progress: Some(true),
            show_document: Some(lsp::ShowDocumentClientCapabilities { support: true }),
        }),
        general: Some(lsp::GeneralClientCapabilities {
            position_encodings: Some(vec![
                PositionEncodingKind::UTF8,
                PositionEncodingKind::UTF32,
                PositionEncodingKind::UTF16,
            ]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn workspace() -> lsp::WorkspaceClientCapabilities {
    lsp::WorkspaceClientCapabilities {
        text_document_content: None,
        folding_range: Some(lsp::FoldingRangeWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        configuration: Some(true),
        did_change_configuration: Some(lsp::DynamicRegistrationClientCapabilities {
            dynamic_registration: Some(false),
        }),
        workspace_folders: Some(true),
        apply_edit: Some(true),
        symbol: Some(lsp::WorkspaceSymbolClientCapabilities {
            dynamic_registration: Some(false),
            resolve_support: Some(lsp::WorkspaceSymbolResolveSupportCapability {
                properties: vec!["location.range".into()],
            }),
            symbol_kind: Some(lsp::SymbolKindCapability {
                value_set: Some(SYMBOL_KINDS.to_vec()),
            }),
            ..Default::default()
        }),
        execute_command: Some(lsp::DynamicRegistrationClientCapabilities {
            dynamic_registration: Some(false),
        }),
        inlay_hint: Some(lsp::InlayHintWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        inline_value: Some(lsp::InlineValueWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        workspace_edit: Some(lsp::WorkspaceEditClientCapabilities {
            metadata_support: Some(true),
            document_changes: Some(true),
            snippet_edit_support: Some(true),
            resource_operations: Some(vec![
                lsp::ResourceOperationKind::Create,
                lsp::ResourceOperationKind::Rename,
                lsp::ResourceOperationKind::Delete,
            ]),
            failure_handling: Some(lsp::FailureHandlingKind::Abort),
            normalizes_line_endings: Some(false),
            change_annotation_support: Some(lsp::ChangeAnnotationWorkspaceEditClientCapabilities {
                groups_on_label: Some(false),
            }),
        }),
        did_change_watched_files: Some(lsp::DidChangeWatchedFilesClientCapabilities {
            dynamic_registration: Some(true),
            relative_pattern_support: Some(true),
        }),
        file_operations: Some(lsp::WorkspaceFileOperationsClientCapabilities {
            will_create: Some(true),
            did_create: Some(true),
            will_rename: Some(true),
            did_rename: Some(true),
            will_delete: Some(true),
            did_delete: Some(true),
            ..Default::default()
        }),
        diagnostics: Some(lsp::DiagnosticWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        semantic_tokens: Some(lsp::SemanticTokensWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        code_lens: Some(lsp::CodeLensWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
    }
}

fn text_document(enable_snippets: bool) -> lsp::TextDocumentClientCapabilities {
    lsp::TextDocumentClientCapabilities {
        filters: Some(lsp::TextDocumentFilterClientCapabilities {
            relative_pattern_support: Some(true),
        }),
        synchronization: Some(lsp::TextDocumentSyncClientCapabilities {
            dynamic_registration: Some(false),
            will_save: Some(true),
            will_save_wait_until: Some(true),
            did_save: Some(true),
        }),
        folding_range: Some(lsp::FoldingRangeClientCapabilities {
            dynamic_registration: Some(false),
            line_folding_only: Some(false),
            folding_range_kind: Some(lsp::FoldingRangeKindCapability {
                value_set: Some(vec![
                    lsp::FoldingRangeKind::Comment,
                    lsp::FoldingRangeKind::Imports,
                    lsp::FoldingRangeKind::Region,
                ]),
            }),
            folding_range: Some(lsp::FoldingRangeCapability {
                collapsed_text: Some(true),
            }),
            ..Default::default()
        }),
        selection_range: Some(lsp::SelectionRangeClientCapabilities {
            dynamic_registration: Some(false),
        }),
        color_provider: Some(lsp::DocumentColorClientCapabilities {
            dynamic_registration: Some(false),
        }),
        semantic_tokens: Some(semantic_tokens()),
        completion: Some(completion(enable_snippets)),
        hover: Some(lsp::HoverClientCapabilities {
            // if not specified, rust-analyzer returns plaintext marked as markdown but
            // badly formatted.
            content_format: Some(vec![lsp::MarkupKind::Markdown]),
            ..Default::default()
        }),
        signature_help: Some(lsp::SignatureHelpClientCapabilities {
            context_support: Some(true),
            signature_information: Some(lsp::SignatureInformationSettings {
                documentation_format: Some(vec![lsp::MarkupKind::Markdown]),
                parameter_information: Some(lsp::ParameterInformationSettings {
                    label_offset_support: Some(true),
                }),
                active_parameter_support: Some(true),
                no_active_parameter_support: Some(true),
            }),
            ..Default::default()
        }),
        rename: Some(lsp::RenameClientCapabilities {
            dynamic_registration: Some(false),
            prepare_support: Some(true),
            prepare_support_default_behavior: None,
            honors_change_annotations: Some(true),
        }),
        formatting: Some(lsp::DocumentFormattingClientCapabilities {
            dynamic_registration: Some(false),
        }),
        range_formatting: Some(lsp::DocumentRangeFormattingClientCapabilities {
            dynamic_registration: Some(false),
            ranges_support: Some(true),
        }),
        on_type_formatting: Some(lsp::DocumentOnTypeFormattingClientCapabilities {
            dynamic_registration: Some(false),
        }),
        code_action: Some(lsp::CodeActionClientCapabilities {
            documentation_support: Some(true),
            tag_support: Some(lsp::CodeActionTagOptions {
                value_set: vec![lsp::CodeActionTag::LLM_GENERATED],
            }),
            code_action_literal_support: Some(lsp::CodeActionLiteralSupport {
                code_action_kind: lsp::CodeActionKindLiteralSupport {
                    value_set: [
                        lsp::CodeActionKind::EMPTY,
                        lsp::CodeActionKind::QUICKFIX,
                        lsp::CodeActionKind::REFACTOR,
                        lsp::CodeActionKind::REFACTOR_EXTRACT,
                        lsp::CodeActionKind::REFACTOR_INLINE,
                        lsp::CodeActionKind::REFACTOR_REWRITE,
                        lsp::CodeActionKind::SOURCE,
                        lsp::CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                        lsp::CodeActionKind::SOURCE_FIX_ALL,
                    ]
                    .iter()
                    .map(|kind| kind.as_str().to_string())
                    .collect(),
                },
            }),
            honors_change_annotations: Some(true),
            is_preferred_support: Some(true),
            disabled_support: Some(true),
            data_support: Some(true),
            resolve_support: Some(CodeActionCapabilityResolveSupport {
                properties: vec!["edit".to_owned(), "command".to_owned()],
            }),
            ..Default::default()
        }),
        diagnostic: Some(lsp::DiagnosticClientCapabilities {
            markup_message_support: None,
            dynamic_registration: Some(false),
            related_document_support: Some(true),
        }),
        publish_diagnostics: Some(lsp::PublishDiagnosticsClientCapabilities {
            version_support: Some(true),
            tag_support: Some(lsp::TagSupport {
                value_set: vec![
                    lsp::DiagnosticTag::UNNECESSARY,
                    lsp::DiagnosticTag::DEPRECATED,
                ],
            }),
            ..Default::default()
        }),
        inline_completion: Some(lsp::InlineCompletionClientCapabilities {
            dynamic_registration: Some(false),
        }),
        inline_value: Some(lsp::InlineValueClientCapabilities {
            dynamic_registration: Some(false),
        }),
        code_lens: Some(lsp::CodeLensClientCapabilities {
            dynamic_registration: Some(false),
            resolve_support: Some(lsp::ClientCodeLensResolveOptions {
                properties: vec!["command".into()],
            }),
        }),
        inlay_hint: Some(lsp::InlayHintClientCapabilities {
            dynamic_registration: Some(false),
            resolve_support: None,
        }),
        document_link: Some(lsp::DocumentLinkClientCapabilities {
            dynamic_registration: Some(false),
            tooltip_support: Some(true),
        }),
        call_hierarchy: Some(lsp::DynamicRegistrationClientCapabilities {
            dynamic_registration: Some(false),
        }),
        linked_editing_range: Some(lsp::LinkedEditingRangeClientCapabilities {
            dynamic_registration: Some(false),
        }),
        document_symbol: Some(lsp::DocumentSymbolClientCapabilities {
            dynamic_registration: Some(false),
            symbol_kind: Some(lsp::SymbolKindCapability {
                value_set: Some(SYMBOL_KINDS.to_vec()),
            }),
            hierarchical_document_symbol_support: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn semantic_tokens() -> lsp::SemanticTokensClientCapabilities {
    lsp::SemanticTokensClientCapabilities {
        dynamic_registration: Some(false),
        requests: lsp::SemanticTokensClientCapabilitiesRequests {
            range: Some(lsp::OneOf::Left(true)),
            full: Some(lsp::SemanticTokensFullOptions::Delta { delta: Some(true) }),
        },
        token_types: [
            "namespace",
            "type",
            "class",
            "enum",
            "interface",
            "struct",
            "typeParameter",
            "parameter",
            "variable",
            "property",
            "enumMember",
            "event",
            "function",
            "method",
            "macro",
            "keyword",
            "modifier",
            "comment",
            "string",
            "number",
            "regexp",
            "operator",
            "decorator",
            "label",
        ]
        .into_iter()
        .map(lsp::SemanticTokenType::new)
        .collect(),
        token_modifiers: [
            "declaration",
            "definition",
            "readonly",
            "static",
            "deprecated",
            "abstract",
            "async",
            "modification",
            "documentation",
            "defaultLibrary",
        ]
        .into_iter()
        .map(lsp::SemanticTokenModifier::new)
        .collect(),
        formats: vec![lsp::TokenFormat::RELATIVE],
        overlapping_token_support: Some(false),
        multiline_token_support: Some(false),
        server_cancel_support: Some(false),
        augments_syntax_tokens: Some(true),
    }
}

fn completion(enable_snippets: bool) -> lsp::CompletionClientCapabilities {
    lsp::CompletionClientCapabilities {
        completion_item: Some(lsp::CompletionItemCapability {
            snippet_support: Some(enable_snippets),
            preselect_support: Some(true),
            label_details_support: Some(true),
            resolve_support: Some(lsp::CompletionItemCapabilityResolveSupport {
                properties: vec![
                    String::from("documentation"),
                    String::from("detail"),
                    String::from("additionalTextEdits"),
                ],
            }),
            insert_replace_support: Some(true),
            commit_characters_support: Some(true),
            insert_text_mode_support: Some(lsp::InsertTextModeSupport {
                value_set: vec![
                    lsp::InsertTextMode::AS_IS,
                    lsp::InsertTextMode::ADJUST_INDENTATION,
                ],
            }),
            deprecated_support: Some(true),
            tag_support: Some(lsp::TagSupport {
                value_set: vec![lsp::CompletionItemTag::DEPRECATED],
            }),
            ..Default::default()
        }),
        completion_item_kind: Some(lsp::CompletionItemKindCapability {
            ..Default::default()
        }),
        insert_text_mode: Some(lsp::InsertTextMode::ADJUST_INDENTATION),
        completion_list: Some(lsp::CompletionListCapability {
            item_defaults: Some(vec![
                "commitCharacters".into(),
                "editRange".into(),
                "insertTextFormat".into(),
                "insertTextMode".into(),
                "data".into(),
            ]),
            apply_kind_support: Some(true),
        }),
        context_support: Some(true),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_completion_snippets_depend_on_the_snippet_setting() {
        let mut enabled = serde_json::to_value(advertised(true)).unwrap();
        let disabled = serde_json::to_value(advertised(false)).unwrap();
        let snippet =
            &mut enabled["textDocument"]["completion"]["completionItem"]["snippetSupport"];
        assert_eq!(*snippet, true);
        *snippet = json!(false);
        assert_eq!(enabled, disabled);
    }

    #[test]
    fn initialize_preserves_encoding_preference_and_workspace_support() {
        let value = serde_json::to_value(advertised(false)).unwrap();
        assert_eq!(
            value["general"]["positionEncodings"],
            json!(["utf-8", "utf-32", "utf-16"])
        );
        assert_eq!(value["workspace"]["workspaceFolders"], true);
        assert_eq!(value["workspace"]["applyEdit"], true);
        assert!(value["workspace"].get("textDocumentContent").is_none());
        assert!(value.get("notebookDocument").is_none());
        assert!(value.get("experimental").is_none());
    }
}
