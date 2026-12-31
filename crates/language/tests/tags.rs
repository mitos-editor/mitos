use std::{sync::LazyLock, time::Duration};

use editor_core::Rope;
use language::{tags, Loader, Syntax};

static LOADER: LazyLock<Loader> =
    LazyLock::new(|| language::loader::default_lang_loader(loader::syntax::Resources::default()));

fn check(language: &str, fixture: &str, trail: &[&str], symbols: &[&str]) {
    let (before, after) = fixture.split_once('|').unwrap();
    let text = Rope::from_str(&format!("{before}{after}\n"));
    let source = text.slice(..);
    let lang = LOADER.language_for_name(language).unwrap();
    let syntax = Syntax::new_with_timeout(source, lang, &LOADER, Duration::from_secs(10)).unwrap();
    let mut nodes = vec![syntax.tree().root_node()];
    while let Some(node) = nodes.pop() {
        assert!(
            node.kind() != "ERROR" && !node.is_missing(),
            "{language}: invalid fixture at {node:?}\n{fixture}"
        );
        nodes.extend(node.children());
    }

    let crumbs: Vec<_> = tags::enclosing_tags(&syntax, &LOADER, source, before.chars().count())
        .map(|tag| tag.name)
        .collect();
    assert_eq!(crumbs, trail, "{language} breadcrumbs: {fixture}");
    let definitions: Vec<_> = tags::tags(&syntax, &LOADER, source, None)
        .map(|tag| tag.name)
        .collect();
    assert_eq!(definitions, symbols, "{language} picker: {fixture}");
}

#[test]
fn methods_and_components_include_their_bodies() {
    check(
        "typescript",
        "const total = function total() { |return 42; };",
        &["total"],
        &[],
    );
    for language in ["javascript", "jsx", "gjs", "typescript", "tsx", "gts"] {
        let symbols: &[&str] = match language {
            "javascript" | "jsx" | "gjs" => &["Cart"],
            _ => &[],
        };
        check(
            language,
            "class Cart { total() { |return 42; } }",
            &["Cart", "total"],
            symbols,
        );
        check(
            language,
            "class Cart { total = () => { |return 42; }; }",
            &["Cart", "total"],
            symbols,
        );
    }
    for language in ["javascript", "jsx", "gjs"] {
        check(
            language,
            "class Cart { total = function total() { |return 42; }; }",
            &["Cart", "total"],
            &["Cart", "total"],
        );
        check(
            language,
            "class Cart { total = function() { |return 42; }; }",
            &["Cart", "total"],
            &["Cart"],
        );
    }
    check(
        "tsx",
        "export const Cart = () => { |return <div/>; }",
        &["Cart"],
        &[],
    );
    check(
        "typescript",
        "interface Cart { total(): |number; }",
        &["Cart", "total"],
        &["Cart"],
    );
    for language in ["svelte", "vue"] {
        check(
            language,
            r#"<script lang="ts">function total() { |return 42; }</script>"#,
            &["total"],
            &[],
        );
    }
    check(
        "ruby",
        "class Cart\n  def self.total\n    |42\n  end\nend",
        &["Cart", "total"],
        &["Cart"],
    );
}

#[test]
fn go_receivers_are_outer_scopes_only() {
    for receiver in ["Cart", "*Cart", "Cart[T]", "*Cart[T]"] {
        let source = format!(
            "package p\n// Total returns the sum.\nfunc (c {receiver}) Total() int {{ |return 42 }}"
        );
        check("go", &source, &["Cart", "Total"], &["Total"]);
    }
    check(
        "go",
        "package p\nfunc Total() int { |return 42 }",
        &["Total"],
        &["Total"],
    );
}

#[test]
fn declaration_names_remain_visible_inside_the_body() {
    check(
        "java",
        "class Cart { int first() { return 1; } int next() { |return 2; } }",
        &["Cart", "next"],
        &["Cart", "first", "next"],
    );
    check("c", "void *get(void) { |return NULL; }", &["get"], &["get"]);
    check("c", "int |run(void) { return 0; }", &["run"], &["run"]);
    check(
        "glsl",
        "float total() { |return 42.0; }",
        &["total"],
        &["total"],
    );
    check("bash", "total() { |echo 42; }", &["total"], &["total"]);
    check("fish", "function total\n  |echo 42\nend", &["total"], &[]);
    check(
        "protobuf",
        r#"syntax = "proto3"; message Cart { message Item { |string id = 1; } }"#,
        &["Cart", "Item"],
        &["Cart", "Item", "id"],
    );
    check(
        "protobuf",
        r#"syntax = "proto3"; service Store { rpc Get (Cart) returns (Cart) { option deprecated = |true; } }"#,
        &["Store", "Get"],
        &["Store", "Get"],
    );
}

#[test]
fn config_sections_end_before_the_next_header() {
    check(
        "toml",
        "[editor]\nicons = true\n[editor.breadcrumb]\n|enable = true",
        &["editor.breadcrumb"],
        &["editor", "editor.breadcrumb"],
    );
    check("toml", "[[language]]\nname = |\"rust\"", &["language"], &[]);
    for language in ["ini", "systemd", "git-config"] {
        check(
            language,
            "[first]\na=1\n[second]\nb=|2",
            &["second"],
            &["first", "second"],
        );
    }
}

#[test]
fn nested_config_shows_containers_without_listing_every_key() {
    check(
        "json",
        r#"{"one\/two": {"n": |33}}"#,
        &[r#""one\/two""#],
        &[],
    );
    for language in ["json", "jsonc", "json-ld"] {
        check(
            language,
            r#"{"old": {}, "café": {"items": [{"key": |42}]}}"#,
            &["café", "items"],
            &[],
        );
    }
    for language in ["yaml", "ansible"] {
        check(
            language,
            "old:\n  x: 1\ncart:\n  items:\n    - key: |42",
            &["cart", "items"],
            &[],
        );
    }
    check("yaml", "cart: {items: [|42]}", &["cart", "items"], &[]);
    check("yaml", "summary: >\n  |text", &[], &[]);
}

#[test]
fn typst_sections_end_at_the_next_heading() {
    check(
        "typst",
        "= Cart\n== First\nBody\n== Next\n|text",
        &["Cart", "Next"],
        &["Cart", "First", "Next"],
    );
    check(
        "typst",
        "= Cart\n== Hello *there* friend\n|Body",
        &["Cart", "== Hello *there* friend"],
        &["Cart", "Hello", "friend"],
    );
    check(
        "typst",
        "= Hello *there* |friend\nBody",
        &["friend"],
        &["Hello", "friend"],
    );
}

#[test]
fn empty_markdown_headings_close_the_previous_section() {
    for language in ["markdown", "mdx"] {
        check(
            language,
            "# Cart\n\n## Items\n\n##\n\n|Body",
            &["Cart"],
            &["Cart", "Items"],
        );
    }
}
