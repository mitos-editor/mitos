//! Runtime grammar and query sources, independent of editor syntax compilation.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use tree_house::tree_sitter::Grammar;

/// Source-file support, independent of native grammars or query compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuerySource {
    Absent,
    Unreadable,
    Readable,
}

impl QuerySource {
    pub fn is_present(self) -> bool {
        self != Self::Absent
    }

    pub fn is_readable(self) -> bool {
        self == Self::Readable
    }
}

/// An ordered set of runtime directories for one language setup.
///
/// Clones share the search paths, but reads remain lazy: files are resolved only
/// when requested. Each file uses the first existing path, including inherited
/// queries, so a higher-priority runtime can override just part of a language.
#[derive(Debug, Clone)]
pub struct Resources {
    directories: Arc<[PathBuf]>,
    query_fallbacks: Arc<[PathBuf]>,
    language_layers: Arc<[toml::Value]>,
}

impl Default for Resources {
    fn default() -> Self {
        Self::new(crate::runtime_dirs().to_vec())
    }
}

impl Resources {
    pub fn new(directories: Vec<PathBuf>) -> Self {
        Self {
            directories: directories.into(),
            query_fallbacks: Arc::default(),
            language_layers: Arc::default(),
        }
    }

    /// Use the first matching query fallback when no runtime directory supplies
    /// the file. Merge extra language defaults in order before user settings.
    pub fn with_language_overlays(
        mut self,
        query_fallbacks: Vec<PathBuf>,
        language_layers: Vec<toml::Value>,
    ) -> Self {
        self.query_fallbacks = query_fallbacks.into();
        self.language_layers = language_layers.into();
        self
    }

    pub fn language_layers(&self) -> &[toml::Value] {
        &self.language_layers
    }

    fn runtime_file(&self, relative: &Path) -> PathBuf {
        crate::runtime_file_in(&self.directories, relative)
    }

    pub fn grammar(&self, name: &str) -> anyhow::Result<Option<Grammar>> {
        let mut components = Path::new(name).components();
        if !matches!(
            (components.next(), components.next()),
            (Some(std::path::Component::Normal(_)), None)
        ) {
            log::warn!("ignoring invalid grammar name {name:?}");
            return Ok(None);
        }

        let mut relative = PathBuf::from("grammars").join(name);
        relative.set_extension(crate::grammar::DYLIB_EXTENSION);
        crate::grammar::load_language(name, &self.runtime_file(&relative))
    }

    fn query_path(&self, language: &str, filename: &str) -> PathBuf {
        let relative = PathBuf::from("queries").join(language).join(filename);
        let runtime = self.runtime_file(&relative);
        if self.query_fallbacks.is_empty() || runtime.exists() {
            return runtime;
        }
        crate::runtime_file_in(&self.query_fallbacks, &relative)
    }

    /// Read one query file without inheritance, retaining I/O errors for health checks.
    pub fn query_file(&self, language: &str, filename: &str) -> std::io::Result<String> {
        std::fs::read_to_string(self.query_path(language, filename))
    }

    /// Inspect the selected source only; an unreadable override does not fall through.
    pub fn query_source(&self, language: &str, filename: &str) -> QuerySource {
        let path = self.query_path(language, filename);
        match std::fs::read_to_string(&path) {
            Ok(_) => QuerySource::Readable,
            Err(_) if path.is_file() => QuerySource::Unreadable,
            Err(_) => QuerySource::Absent,
        }
    }

    /// Resolve query inheritance using the same per-file runtime precedence.
    /// Missing or unreadable query files remain empty, matching editor behavior.
    pub fn query(&self, language: &str, filename: &str) -> String {
        tree_house::read_query(language, |language| {
            self.query_file(language, filename).unwrap_or_default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, language: &str, filename: &str, text: &str) {
        let dir = root.join("queries").join(language);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(filename), text).unwrap();
    }

    #[test]
    fn inheritance_uses_per_file_precedence_for_every_parent() {
        let high = tempfile::tempdir().unwrap();
        let low = tempfile::tempdir().unwrap();
        write(
            low.path(),
            "child",
            "highlights.scm",
            "; inherits: parent\n; child\n",
        );
        write(low.path(), "parent", "highlights.scm", "; lower parent\n");
        write(
            high.path(),
            "parent",
            "highlights.scm",
            "; inherits: grand\n; upper parent\n",
        );
        write(low.path(), "grand", "highlights.scm", "; grand\n");
        write(low.path(), "child", "indents.scm", "; lower indents\n");
        let resources = Resources::new(vec![high.path().into(), low.path().into()]);
        let query = resources.query("child", "highlights.scm");
        assert!(query.contains("; upper parent"));
        assert!(!query.contains("; lower parent"));
        assert!(!query.contains("inherits:"));
        assert!(query.find("; grand").unwrap() < query.find("; upper parent").unwrap());
        assert!(query.find("; upper parent").unwrap() < query.find("; child").unwrap());
        assert_eq!(resources.query("child", "indents.scm"), "; lower indents\n");
        // Health checks inspect the local file instead of expanding inheritance.
        assert!(resources
            .query_file("child", "highlights.scm")
            .unwrap()
            .contains("inherits:"));
    }

    #[test]
    fn missing_and_unreadable_queries_remain_empty_without_falling_through() {
        let high = tempfile::tempdir().unwrap();
        let low = tempfile::tempdir().unwrap();
        write(
            low.path(),
            "test",
            "highlights.scm",
            "; valid lower query\n",
        );
        write(high.path(), "test", "highlights.scm", "");
        let resources = Resources::new(vec![high.path().into(), low.path().into()]);
        assert_eq!(resources.query("test", "highlights.scm"), "");
        std::fs::write(high.path().join("queries/test/highlights.scm"), [0xff]).unwrap();
        assert!(resources.query_file("test", "highlights.scm").is_err());
        assert_eq!(resources.query("test", "highlights.scm"), "");
        assert!(resources.query_file("missing", "highlights.scm").is_err());
        assert_eq!(resources.query("missing", "highlights.scm"), "");
    }

    #[test]
    fn query_overlays_fill_gaps_in_runtime_queries() {
        let runtime = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        let resources = Resources::new(vec![runtime.path().into()])
            .with_language_overlays(vec![fallback.path().into()], Vec::new());
        write(fallback.path(), "test", "highlights.scm", "; fallback\n");
        write(
            fallback.path(),
            "test",
            "indents.scm",
            "; fallback indents\n",
        );
        write(runtime.path(), "test", "highlights.scm", "; runtime\n");
        assert_eq!(resources.query("test", "highlights.scm"), "; runtime\n");
        assert_eq!(
            resources.query("test", "indents.scm"),
            "; fallback indents\n"
        );
    }

    #[test]
    fn independent_sources_read_lazily_without_changing_process_paths() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let a = Resources::new(vec![first.path().into()]);
        let b = Resources::new(vec![second.path().into()]);
        assert_eq!(a.query("test", "highlights.scm"), "");
        write(first.path(), "test", "highlights.scm", "; first\n");
        write(second.path(), "test", "highlights.scm", "; second\n");
        assert_eq!(a.query("test", "highlights.scm"), "; first\n");
        assert_eq!(b.query("test", "highlights.scm"), "; second\n");
        write(first.path(), "test", "highlights.scm", "; updated\n");
        assert_eq!(a.clone().query("test", "highlights.scm"), "; updated\n");
        assert_eq!(b.query("test", "highlights.scm"), "; second\n");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn grammar_names_cannot_escape_runtime_directories() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("runtime");
        std::fs::create_dir_all(runtime.join("grammars")).unwrap();
        let escaped = dir.path().join("escaped");
        std::fs::write(
            escaped.with_extension(crate::grammar::DYLIB_EXTENSION),
            "invalid library",
        )
        .unwrap();
        let resources = Resources::new(vec![runtime]);
        for name in [escaped.to_str().unwrap(), "../../escaped", "../escaped", ""] {
            assert!(resources.grammar(name).unwrap().is_none(), "{name:?}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn missing_grammars_are_optional_but_invalid_libraries_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let resources = Resources::new(vec![dir.path().into()]);
        assert!(resources.grammar("resource_test").unwrap().is_none());
        let grammar_dir = dir.path().join("grammars");
        std::fs::create_dir(&grammar_dir).unwrap();
        std::fs::write(
            grammar_dir
                .join("resource_test")
                .with_extension(crate::grammar::DYLIB_EXTENSION),
            "invalid library",
        )
        .unwrap();
        assert!(resources.grammar("resource_test").is_err());
    }
}
