use crate::queries;
use editor_core::highlight::{Highlight, HighlightEvent, OverlayHighlights};

#[cfg(test)]
mod injection_tests;
#[cfg(test)]
mod resource_tests;

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt, iter,
    ops::{self, RangeBounds},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use anyhow::Result;
use arc_swap::{ArcSwap, Guard};
use foldhash::HashSet;
use language_config::{
    Configuration, FileType, LanguageConfiguration, LanguageServerConfiguration,
};
use loader::syntax::Resources;
use ropey::RopeSlice;
use stdx::rope::RopeSliceExt as _;
use tree_house::{
    highlighter,
    query_iter::QueryIter,
    tree_sitter::{
        query::{InvalidPredicateError, UserPredicate},
        Capture, Grammar, InactiveQueryCursor, InputEdit, Node, Pattern, Query, RopeInput, Tree,
    },
    Error, InjectionLanguageMarker, LanguageConfig as SyntaxConfig, Layer,
};

use crate::indent::IndentQuery;
use crate::{tree_sitter, Language};
use editor_core::ChangeSet;

pub use tree_house::{
    query_iter::{CapturedMatch, QueryIterEvent, QueryMatchIter, QueryMatchIterEvent},
    Error as HighlighterError, LanguageLoader, TreeCursor, TREE_SITTER_MATCH_LIMIT,
};

static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);
fn next_revision() -> u64 {
    NEXT_REVISION.fetch_add(1, Ordering::Relaxed)
}
#[derive(Debug)]
struct HighlightRevision(AtomicU64);
impl Default for HighlightRevision {
    fn default() -> Self {
        Self(AtomicU64::new(next_revision()))
    }
}

#[derive(Debug)]
pub struct LanguageData {
    config: Arc<LanguageConfiguration>,
    grammar: Mutex<Option<Grammar>>,
    syntax: OnceLock<Option<SyntaxConfig>>,
    indent_query: OnceLock<Option<IndentQuery>>,
    textobject_query: OnceLock<Option<TextObjectQuery>>,
    tag_query: OnceLock<Option<TagQuery>>,
    rainbow_query: OnceLock<Option<RainbowQuery>>,
    spellcheck_query: OnceLock<Option<SpellcheckQuery>>,
    fold_query: OnceLock<Option<FoldQuery>>,
}

impl LanguageData {
    fn new(config: LanguageConfiguration) -> Self {
        Self {
            config: Arc::new(config),
            grammar: Mutex::new(None),
            syntax: OnceLock::new(),
            indent_query: OnceLock::new(),
            textobject_query: OnceLock::new(),
            tag_query: OnceLock::new(),
            rainbow_query: OnceLock::new(),
            spellcheck_query: OnceLock::new(),
            fold_query: OnceLock::new(),
        }
    }

    pub fn config(&self) -> &Arc<LanguageConfiguration> {
        &self.config
    }

    fn grammar(&self, loader: &Loader) -> Result<Option<Grammar>> {
        // Cache successes only: a missing or broken library can be installed later.
        let mut grammar = self.grammar.lock().unwrap();
        if grammar.is_none() {
            let name = self
                .config
                .grammar
                .as_deref()
                .unwrap_or(&self.config.language_id);
            *grammar = loader.resources.grammar(name)?;
        }
        Ok(*grammar)
    }

    fn load_syntax_config(&self, loader: &Loader) -> Result<Option<SyntaxConfig>> {
        let name = &self.config.language_id;
        let Some(grammar) = self.grammar(loader)? else {
            log::info!("Skipping syntax config for '{name}' because the parser's shared library does not exist");
            return Ok(None);
        };
        queries::compile_syntax_config(
            grammar,
            name,
            &loader.resources.query(name, "highlights.scm"),
            &loader.resources.query(name, "injections.scm"),
            &loader.resources.query(name, "locals.scm"),
            &loader.scopes(),
        )
        .map(Some)
    }

    fn syntax_config(&self, loader: &Loader) -> Option<&SyntaxConfig> {
        self.syntax
            .get_or_init(|| {
                self.load_syntax_config(loader)
                    .map_err(|err| {
                        log::error!("{err:#}");
                    })
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    fn load_indent_query(&self, grammar: Grammar, loader: &Loader) -> Result<Option<IndentQuery>> {
        let name = &self.config.language_id;
        queries::compile_indent_query(grammar, name, &loader.resources.query(name, "indents.scm"))
    }

    fn indent_query(&self, loader: &Loader) -> Option<&IndentQuery> {
        self.query(loader, &self.indent_query, Self::load_indent_query)
    }

    fn load_textobject_query(
        &self,
        grammar: Grammar,
        loader: &Loader,
    ) -> Result<Option<TextObjectQuery>> {
        let name = &self.config.language_id;
        queries::compile_textobject_query(
            grammar,
            name,
            &loader.resources.query(name, "textobjects.scm"),
        )
    }

    fn textobject_query(&self, loader: &Loader) -> Option<&TextObjectQuery> {
        self.query(loader, &self.textobject_query, Self::load_textobject_query)
    }

    fn load_tag_query(&self, grammar: Grammar, loader: &Loader) -> Result<Option<TagQuery>> {
        let name = &self.config.language_id;
        queries::compile_tag_query(grammar, name, &loader.resources.query(name, "tags.scm"))
    }

    fn tag_query(&self, loader: &Loader) -> Option<&TagQuery> {
        self.query(loader, &self.tag_query, Self::load_tag_query)
    }

    fn load_rainbow_query(
        &self,
        grammar: Grammar,
        loader: &Loader,
    ) -> Result<Option<RainbowQuery>> {
        let name = &self.config.language_id;
        queries::compile_rainbow_query(grammar, name, &loader.resources.query(name, "rainbows.scm"))
    }

    fn rainbow_query(&self, loader: &Loader) -> Option<&RainbowQuery> {
        self.query(loader, &self.rainbow_query, Self::load_rainbow_query)
    }

    fn load_spellcheck_query(
        &self,
        grammar: Grammar,
        loader: &Loader,
    ) -> Result<Option<SpellcheckQuery>> {
        let name = &self.config.language_id;
        queries::compile_spellcheck_query(
            grammar,
            name,
            &loader.resources.query(name, "spellcheck.scm"),
        )
    }

    fn spellcheck_query(&self, loader: &Loader) -> Option<&SpellcheckQuery> {
        self.query(loader, &self.spellcheck_query, Self::load_spellcheck_query)
    }

    fn load_fold_query(&self, grammar: Grammar, loader: &Loader) -> Result<Option<FoldQuery>> {
        let name = &self.config.language_id;
        queries::compile_fold_query(grammar, name, &loader.resources.query(name, "folds.scm"))
    }

    fn fold_query(&self, loader: &Loader) -> Option<&FoldQuery> {
        self.query(loader, &self.fold_query, Self::load_fold_query)
    }

    fn query<'a, T>(
        &self,
        loader: &Loader,
        cache: &'a OnceLock<Option<T>>,
        load: fn(&Self, Grammar, &Loader) -> Result<Option<T>>,
    ) -> Option<&'a T> {
        cache
            .get_or_init(|| {
                // Preserve the editor feature gate on successful highlighting.
                let grammar = self.syntax_config(loader)?.grammar;
                load(self, grammar, loader)
                    .inspect_err(|error| log::error!("{error:#}"))
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    fn reconfigure(&self, scopes: &[String]) {
        if let Some(Some(config)) = self.syntax.get() {
            reconfigure_highlights(config, scopes);
        }
    }
}

pub(crate) fn reconfigure_highlights(config: &SyntaxConfig, recognized_names: &[String]) {
    config.configure(move |capture_name| {
        iter::successors(Some(capture_name), |scope| {
            scope.rsplit_once('.').map(|(parent, _)| parent)
        })
        .find_map(|scope| recognized_names.iter().position(|name| name == scope))
        .map(|idx| highlighter::Highlight::new(idx as u32))
    });
}

#[derive(Debug, Default)]
pub struct Loader {
    resources: Resources,
    languages: Vec<LanguageData>,
    languages_by_extension: HashMap<String, Language>,
    languages_by_shebang: HashMap<String, Language>,
    languages_glob_matcher: FileTypeGlobMatcher,
    language_server_configs: HashMap<String, LanguageServerConfiguration>,
    scopes: ArcSwap<Vec<String>>,
    highlight_revision: HighlightRevision,
}

pub type LoaderError = globset::Error;

impl Loader {
    /// Resolve a parser without highlight queries. Successful loads are shared;
    /// missing or broken libraries remain retryable until installed or repaired.
    pub fn grammar(&self, language: Language) -> Result<Option<Grammar>> {
        self.language(language).grammar(self)
    }

    pub fn new(config: Configuration, resources: Resources) -> Result<Self, LoaderError> {
        let mut languages = Vec::with_capacity(config.language.len());
        let mut languages_by_extension = HashMap::new();
        let mut languages_by_shebang = HashMap::new();
        let mut file_type_globs = Vec::new();

        for config in config.language {
            let language = Language(languages.len() as u32);

            for file_type in &config.file_types {
                match file_type {
                    FileType::Extension(extension) => {
                        languages_by_extension.insert(extension.clone(), language);
                    }
                    FileType::Glob(glob) => {
                        file_type_globs.push(FileTypeGlob::new(glob.to_owned(), language));
                    }
                };
            }
            for shebang in &config.shebangs {
                languages_by_shebang.insert(shebang.clone(), language);
            }

            languages.push(LanguageData::new(config));
        }

        Ok(Self {
            resources,
            languages,
            languages_by_extension,
            languages_by_shebang,
            languages_glob_matcher: FileTypeGlobMatcher::new(file_type_globs)?,
            language_server_configs: config.language_server,
            scopes: ArcSwap::from_pointee(Vec::new()),
            highlight_revision: HighlightRevision::default(),
        })
    }

    /// Resource paths selected for this loader. Reloads retain the same source.
    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    /// Compile every query kind through the editor's loading path, returning errors
    /// instead of logging and caching them. Used by repository query validation.
    pub fn validate_queries(&self, language: Language) -> Result<()> {
        let data = self.language(language);
        let Some(syntax) = data.load_syntax_config(self)? else {
            return Ok(());
        };
        let grammar = syntax.grammar;
        data.load_indent_query(grammar, self)?;
        data.load_textobject_query(grammar, self)?;
        data.load_tag_query(grammar, self)?;
        data.load_rainbow_query(grammar, self)?;
        data.load_spellcheck_query(grammar, self)?;
        data.load_fold_query(grammar, self)?;
        Ok(())
    }

    pub fn languages(&self) -> impl ExactSizeIterator<Item = (Language, &LanguageData)> {
        self.languages
            .iter()
            .enumerate()
            .map(|(idx, data)| (Language(idx as u32), data))
    }

    pub fn language_configs(&self) -> impl ExactSizeIterator<Item = &LanguageConfiguration> {
        self.languages.iter().map(|language| &*language.config)
    }

    pub fn language(&self, lang: Language) -> &LanguageData {
        &self.languages[lang.idx()]
    }

    pub fn language_for_name(&self, name: impl PartialEq<String>) -> Option<Language> {
        self.languages.iter().enumerate().find_map(|(idx, config)| {
            (name == config.config.language_id).then_some(Language(idx as u32))
        })
    }

    /// Resolve a configured file extension without applying filename glob rules.
    pub fn language_for_extension(&self, extension: &str) -> Option<Language> {
        self.languages_by_extension.get(extension).copied()
    }

    pub fn language_for_scope(&self, scope: &str) -> Option<Language> {
        self.languages.iter().enumerate().find_map(|(idx, config)| {
            (scope == config.config.scope).then_some(Language(idx as u32))
        })
    }

    /// Resolve document language tags by exact name, file extension, then longest
    /// injection-regex match. Shared by all queries using `@injection.language`.
    pub fn language_for_match(&self, text: RopeSlice) -> Option<Language> {
        // PERF: If the name matches up with the id, then this saves the need to do expensive regex.
        let shortcircuit = self.language_for_name(text);
        if shortcircuit.is_some() {
            return shortcircuit;
        }

        // Prefer a known extension over a partial regex match: for example, `c++`
        // must select C++ rather than matching C's injection regex.
        let marker: Cow<str> = text.into();
        if let Some(language) = self.language_for_extension(marker.as_ref()) {
            return Some(language);
        }

        let mut best_match_length = 0;
        let mut best_match_position = None;
        for (idx, data) in self.languages.iter().enumerate() {
            if let Some(injection_regex) = &data.config.injection_regex
                && let Some(mat) = injection_regex.find(text.regex_input())
            {
                let length = mat.end() - mat.start();
                if length > best_match_length {
                    best_match_position = Some(idx);
                    best_match_length = length;
                }
            }
        }

        best_match_position.map(|i| Language(i as u32))
    }

    pub fn language_for_filename(&self, path: &Path) -> Option<Language> {
        // Find all the language configurations that match this file name
        // or a suffix of the file name.

        // TODO: content_regex handling conflict resolution
        self.languages_glob_matcher
            .language_for_path(path)
            .or_else(|| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .and_then(|extension| self.language_for_extension(extension))
            })
    }

    pub fn language_for_shebang(&self, text: RopeSlice) -> Option<Language> {
        // NOTE: this is slightly different than the one for injection markers in tree-house. It
        // is anchored at the beginning.
        let marker = shebang_interpreter(text)?;
        self.language_for_shebang_marker(marker)
    }

    fn language_for_shebang_marker(&self, marker: RopeSlice) -> Option<Language> {
        // Injection queries may capture a full shebang and script instead of just a name.
        let marker = shebang_interpreter(marker).unwrap_or(marker);
        let shebang: Cow<str> = marker.into();
        self.languages_by_shebang.get(shebang.as_ref()).copied()
    }

    pub fn indent_query(&self, lang: Language) -> Option<&IndentQuery> {
        self.language(lang).indent_query(self)
    }

    pub fn textobject_query(&self, lang: Language) -> Option<&TextObjectQuery> {
        self.language(lang).textobject_query(self)
    }

    pub fn tag_query(&self, lang: Language) -> Option<&TagQuery> {
        self.language(lang).tag_query(self)
    }

    fn rainbow_query(&self, lang: Language) -> Option<&RainbowQuery> {
        self.language(lang).rainbow_query(self)
    }

    fn spellcheck_query(&self, lang: Language) -> Option<&SpellcheckQuery> {
        self.language(lang).spellcheck_query(self)
    }

    pub fn language_server_configs(&self) -> &HashMap<String, LanguageServerConfiguration> {
        &self.language_server_configs
    }

    pub fn scopes(&self) -> Guard<Arc<Vec<String>>> {
        self.scopes.load()
    }

    pub fn set_scopes(&self, scopes: Vec<String>) {
        self.scopes.store(Arc::new(scopes));
        self.refresh_highlights();
    }

    /// Identity of the current highlight configuration, including in-place refreshes.
    pub fn highlight_revision(&self) -> u64 {
        self.highlight_revision.0.load(Ordering::Acquire)
    }

    /// Apply the current theme's scopes to initialized languages.
    /// Background syntax initialization calls this before publishing its result,
    /// since a theme change may have missed queries that were still compiling.
    pub fn refresh_highlights(&self) {
        self.highlight_revision
            .0
            .store(next_revision(), Ordering::Release);
        let scopes = self.scopes();
        for data in &self.languages {
            data.reconfigure(&scopes);
        }
        self.highlight_revision
            .0
            .store(next_revision(), Ordering::Release);
    }
}

impl LanguageLoader for Loader {
    fn language_for_marker(&self, marker: InjectionLanguageMarker) -> Option<Language> {
        match marker {
            InjectionLanguageMarker::Name(name) => self.language_for_name(name),
            InjectionLanguageMarker::Match(text) => self.language_for_match(text),
            InjectionLanguageMarker::Filename(text) => {
                let path: Cow<str> = text.into();
                self.language_for_filename(Path::new(path.as_ref()))
            }
            InjectionLanguageMarker::Shebang(text) => self.language_for_shebang_marker(text),
        }
    }

    fn get_config(&self, lang: Language) -> Option<&SyntaxConfig> {
        self.languages[lang.idx()].syntax_config(self)
    }
}

impl Loader {
    /// Compile the syntax configurations of `languages` on the calling worker.
    ///
    /// Keeping compilation on that worker preserves the caller's concurrency limit
    /// even for documents with many injected languages. Already compiled languages
    /// return immediately.
    pub fn compile_syntax_configs(&self, languages: &[Language]) {
        for &language in languages {
            self.language(language).syntax_config(self);
        }
    }
}

/// Serves only syntax configurations that have already been compiled.
///
/// Parsing through it never compiles queries: injections of languages that are not
/// compiled yet are skipped and recorded, so the caller can compile them off-thread.
struct CompiledLanguages<'a> {
    loader: &'a Loader,
    missing: std::cell::RefCell<Vec<Language>>,
}

impl<'a> CompiledLanguages<'a> {
    fn new(loader: &'a Loader) -> Self {
        Self {
            loader,
            missing: Default::default(),
        }
    }
}

impl LanguageLoader for CompiledLanguages<'_> {
    fn language_for_marker(&self, marker: InjectionLanguageMarker) -> Option<Language> {
        let language = self.loader.language_for_marker(marker)?;
        if self.loader.language(language).syntax.get().is_some() {
            return Some(language);
        }
        let mut missing = self.missing.borrow_mut();
        if !missing.contains(&language) {
            missing.push(language);
        }
        None
    }

    fn get_config(&self, lang: Language) -> Option<&SyntaxConfig> {
        self.loader.language(lang).syntax.get()?.as_ref()
    }
}

fn shebang_interpreter(text: RopeSlice) -> Option<RopeSlice> {
    use std::sync::LazyLock;
    use stdx::rope::Regex;

    const NIX_SHELL: &str = r"(?m)^#!\s*(?:\S*[/\\](?:env\s+(?:\-\S+\s+)*)?)?(?:nix-shell(?:\s+[^\n]*)?\s-i|nix(?:\s+[^\n]*)?\s(?:--command|-c))\s+([^\s\.\d]+)";
    const SHEBANG: &str = r"^#!\s*(?:\S*[/\\](?:env\s+(?:\-\S+\s+)*)?)?([^\s\.\d]+)";

    static NIX_SHELL_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(NIX_SHELL).unwrap());
    static SHEBANG_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(SHEBANG).unwrap());

    let marker = SHEBANG_REGEX
        .captures_iter(regex_cursor::Input::new(text))
        .next()
        .map(|cap| text.slice(cap.get_group(1).unwrap().range()))?;
    if !matches!(Cow::<str>::from(marker).as_ref(), "nix" | "nix-shell") {
        return Some(marker);
    }
    NIX_SHELL_REGEX
        .captures_iter(regex_cursor::Input::new(text))
        .next()
        .map(|cap| text.slice(cap.get_group(1).unwrap().range()))
        .or(Some(marker))
}

#[derive(Debug)]
struct FileTypeGlob {
    glob: globset::Glob,
    language: Language,
}

impl FileTypeGlob {
    pub fn new(glob: globset::Glob, language: Language) -> Self {
        Self { glob, language }
    }
}

#[derive(Debug)]
struct FileTypeGlobMatcher {
    matcher: globset::GlobSet,
    file_types: Vec<FileTypeGlob>,
}

impl Default for FileTypeGlobMatcher {
    fn default() -> Self {
        Self {
            matcher: globset::GlobSet::empty(),
            file_types: Default::default(),
        }
    }
}

impl FileTypeGlobMatcher {
    fn new(file_types: Vec<FileTypeGlob>) -> Result<Self, globset::Error> {
        let mut builder = globset::GlobSetBuilder::new();
        for file_type in &file_types {
            builder.add(file_type.glob.clone());
        }

        Ok(Self {
            matcher: builder.build()?,
            file_types,
        })
    }

    fn language_for_path(&self, path: &Path) -> Option<Language> {
        self.matcher
            .matches(path)
            .iter()
            .filter_map(|idx| self.file_types.get(*idx))
            .max_by_key(|file_type| file_type.glob.glob().len())
            .map(|file_type| file_type.language)
    }
}

#[derive(Debug, Clone)]
pub struct Syntax {
    inner: tree_house::Syntax,
    revision: u64,
}

/// Raw highlights at possible line-comment prefixes, scoped to the owning language.
#[derive(Default)]
pub struct CommentPrefixes {
    comments: HashMap<(Language, u32), bool>,
}

impl CommentPrefixes {
    /// Keep text-based detection when no highlight starts at the prefix.
    pub fn is_comment(&self, language: Language, byte: usize) -> bool {
        self.comments
            .get(&(language, byte as u32))
            .copied()
            .unwrap_or(true)
    }
}

const PARSE_TIMEOUT: Duration = Duration::from_millis(500);

impl Syntax {
    /// Identity of this parsed state, including publication at an unchanged text version.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Parse using the editor's interactive time budget.
    pub fn new(source: RopeSlice, language: Language, loader: &Loader) -> Result<Self, Error> {
        Self::new_with_timeout(source, language, loader, PARSE_TIMEOUT)
    }

    /// Parse with an explicit per-layer time budget.
    ///
    /// Batch analysis can allow more time for construction. Subsequent calls to
    /// [`Self::update`] retain the interactive budget.
    pub fn new_with_timeout(
        source: RopeSlice,
        language: Language,
        loader: &Loader,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let inner = tree_house::Syntax::new(source, language, timeout, loader)?;
        Ok(Self {
            inner,
            revision: next_revision(),
        })
    }

    /// Parse, compiling only the root language's queries.
    ///
    /// Injections whose languages are not compiled yet are left out of the tree and
    /// returned, so a first tree can be shown while those languages compile with
    /// [`Loader::compile_syntax_configs`]. An empty list means the tree is complete.
    pub fn new_with_compiled(
        source: RopeSlice,
        language: Language,
        loader: &Loader,
    ) -> Result<(Self, Vec<Language>), Error> {
        loader.language(language).syntax_config(loader);
        let compiled = CompiledLanguages::new(loader);
        let inner = tree_house::Syntax::new(source, language, PARSE_TIMEOUT, &compiled)?;
        Ok((
            Self {
                inner,
                revision: next_revision(),
            },
            compiled.missing.into_inner(),
        ))
    }

    /// Like [`Self::update`], but never compiles queries for newly injected languages.
    ///
    /// Used while injected languages are still compiling in the background, so an edit
    /// cannot stall the editor thread on query compilation.
    pub fn update_compiled(
        &mut self,
        old_source: RopeSlice,
        source: RopeSlice,
        changeset: &ChangeSet,
        loader: &Loader,
    ) -> Result<(), Error> {
        self.update_with_loader(
            old_source,
            source,
            changeset,
            &CompiledLanguages::new(loader),
        )
    }

    pub fn update(
        &mut self,
        old_source: RopeSlice,
        source: RopeSlice,
        changeset: &ChangeSet,
        loader: &Loader,
    ) -> Result<(), Error> {
        self.update_with_loader(old_source, source, changeset, loader)
    }

    fn update_with_loader(
        &mut self,
        old_source: RopeSlice,
        source: RopeSlice,
        changeset: &ChangeSet,
        loader: &impl tree_house::LanguageLoader,
    ) -> Result<(), Error> {
        // Read the clock only when requested. The dependency owns tree edits,
        // parsing, and injection/local queries; report their combined cost honestly.
        let started = log::log_enabled!(target: "mitos::syntax_update", log::Level::Debug)
            .then(std::time::Instant::now);
        let edits = generate_edits(old_source, changeset);
        let prepared = started.map(|_| std::time::Instant::now());
        let result = if edits.is_empty() {
            Ok(())
        } else {
            self.revision = next_revision();
            self.inner.update(source, PARSE_TIMEOUT, &edits, loader)
        };
        if let (Some(started), Some(prepared)) = (started, prepared) {
            log::debug!(target: "mitos::syntax_update",
                "bytes={} edits={} edit_generation_us={} syntax_update_us={} success={}",
                source.len(), edits.len(), prepared.duration_since(started).as_micros(),
                prepared.elapsed().as_micros(), result.is_ok());
        }
        result
    }

    pub fn layer(&self, layer: Layer) -> &tree_house::LayerData {
        self.inner.layer(layer)
    }

    pub fn root_layer(&self) -> Layer {
        self.inner.root()
    }

    /// Finds the smallest injection layer which fully includes the range `start..=end`.
    ///
    /// This is the same as using the last item in the `layers_for_byte_range` iterator.
    pub fn layer_for_byte_range(&self, start: u32, end: u32) -> Layer {
        self.inner.layer_for_byte_range(start, end)
    }

    /// Returns an iterator of layers which **fully include** the byte range `start..=end`.
    ///
    /// The iterator is non-empty and the root is always the first element. Other layers are
    /// returned in decreasing order based on the size of each layer. I.e. the last element is
    /// the smallest layer including the byte range.
    pub fn layers_for_byte_range(
        &self,
        start: u32,
        end: u32,
    ) -> impl Iterator<Item = Layer> + use<'_> {
        self.inner.layers_for_byte_range(start, end)
    }

    pub fn root_language(&self) -> Language {
        self.layer(self.root_layer()).language
    }

    pub fn tree(&self) -> &Tree {
        self.inner.tree()
    }

    pub fn tree_for_byte_range(&self, start: u32, end: u32) -> &Tree {
        self.inner.tree_for_byte_range(start, end)
    }

    pub fn named_descendant_for_byte_range(&self, start: u32, end: u32) -> Option<Node<'_>> {
        self.inner.named_descendant_for_byte_range(start, end)
    }

    pub fn descendant_for_byte_range(&self, start: u32, end: u32) -> Option<Node<'_>> {
        self.inner.descendant_for_byte_range(start, end)
    }

    pub fn walk(&self) -> TreeCursor<'_> {
        self.inner.walk()
    }

    pub fn highlighter<'a>(
        &'a self,
        source: RopeSlice<'a>,
        loader: &'a Loader,
        range: impl RangeBounds<u32>,
    ) -> Highlighter<'a> {
        Highlighter::new(&self.inner, source, loader, range)
    }

    pub fn query_iter<'a, QueryLoader, LayerState, Range>(
        &'a self,
        source: RopeSlice<'a>,
        loader: QueryLoader,
        range: Range,
    ) -> QueryIter<'a, 'a, QueryLoader, LayerState>
    where
        QueryLoader: FnMut(Language) -> Option<&'a Query> + 'a,
        LayerState: Default,
        Range: RangeBounds<u32>,
    {
        QueryIter::new(&self.inner, source, loader, range)
    }

    pub fn tags<'a>(
        &'a self,
        source: RopeSlice<'a>,
        loader: &'a Loader,
        range: impl RangeBounds<u32>,
    ) -> QueryMatchIter<'a, 'a, impl FnMut(Language) -> Option<&'a Query> + 'a, ()> {
        QueryMatchIter::new(
            &self.inner,
            source,
            |lang| loader.tag_query(lang).map(|q| &q.query),
            range,
        )
    }

    /// Classify prefixes from the original capture names, independent of theme scopes.
    pub fn comment_prefixes(
        &self,
        source: RopeSlice,
        loader: &Loader,
        ranges: impl IntoIterator<Item = ops::Range<u32>>,
    ) -> CommentPrefixes {
        let mut prefixes = CommentPrefixes::default();
        for range in ranges {
            let mut captures = self.query_iter::<_, (), _>(
                source,
                |lang| {
                    let data = loader.language(lang);
                    data.config().comment_tokens.as_ref()?;
                    Some(&data.syntax_config(loader)?.highlight_query.query)
                },
                range.clone(),
            );
            while let Some(event) = captures.next() {
                let QueryIterEvent::Match(mat) = event else {
                    continue;
                };
                let start = mat.node.start_byte();
                if !range.contains(&start) {
                    continue;
                }
                let lang = captures.current_language();
                let data = loader.language(lang);
                let Some(tokens) = &data.config().comment_tokens else {
                    continue;
                };
                let suffix = source.slice(start as usize..);
                if !tokens.iter().any(|token| suffix.starts_with(token)) {
                    continue;
                }
                let config = data
                    .syntax_config(loader)
                    .expect("a capture requires a highlight query");
                let name = config.highlight_query.query.capture_name(mat.capture);
                if name.starts_with('_') || name.starts_with("local.") {
                    continue;
                }
                // A comment can also have a capture for its opening punctuation.
                let comment = name == "comment" || name.starts_with("comment.");
                *prefixes.comments.entry((lang, start)).or_default() |= comment;
            }
        }
        prefixes
    }

    /// Regions captured by `@fold`, including injected languages.
    /// Presentation policy and closed state belong to the view.
    pub fn fold_ranges(
        &self,
        source: RopeSlice,
        loader: &Loader,
        range: impl RangeBounds<u32>,
    ) -> Vec<FoldRange> {
        let mut ranges = Vec::new();
        let mut iter = self.query_iter::<_, (), _>(
            source,
            |lang| loader.language(lang).fold_query(loader).map(|q| &q.query),
            range,
        );
        while let Some(event) = iter.next() {
            let QueryIterEvent::Match(mat) = event else {
                continue;
            };
            let query = loader
                .language(iter.current_language())
                .fold_query(loader)
                .expect("a fold capture requires a fold query");
            if Some(mat.capture) == query.capture {
                ranges.push(FoldRange::new(source, &mat.node));
            }
        }
        ranges
    }

    pub fn rainbow_highlights(
        &self,
        source: RopeSlice,
        rainbow_length: usize,
        loader: &Loader,
        ranges: impl IntoIterator<Item = ops::Range<u32>>,
    ) -> OverlayHighlights {
        struct RainbowScope<'tree> {
            end: u32,
            node: Option<Node<'tree>>,
            highlight: Highlight,
        }

        let mut highlights = Vec::new();
        for range in ranges {
            // Queries retain containing scope captures at each range boundary, so
            // nesting resumes after folds without visiting their hidden brackets.
            let mut scope_stack = Vec::<RainbowScope>::new();
            let mut query_iter = self.query_iter::<_, (), _>(
                source,
                |lang| loader.rainbow_query(lang).map(|q| &q.query),
                range.clone(),
            );

            while let Some(event) = query_iter.next() {
                let QueryIterEvent::Match(mat) = event else {
                    continue;
                };

                let rainbow_query = loader
                    .rainbow_query(query_iter.current_language())
                    .expect("language must have a rainbow query to emit matches");

                let byte_range = mat.node.byte_range();
                // Pop any scopes that end before this capture begins.
                while scope_stack
                    .last()
                    .is_some_and(|scope| byte_range.start >= scope.end)
                {
                    scope_stack.pop();
                }

                let capture = Some(mat.capture);
                if capture == rainbow_query.scope_capture {
                    scope_stack.push(RainbowScope {
                        end: byte_range.end,
                        node: if rainbow_query
                            .include_children_patterns
                            .contains(&mat.pattern)
                        {
                            None
                        } else {
                            Some(mat.node.clone())
                        },
                        highlight: Highlight::new((scope_stack.len() % rainbow_length) as u32),
                    });
                } else if capture == rainbow_query.bracket_capture
                    && byte_range.start >= range.start
                    && byte_range.end <= range.end
                    && let Some(scope) = scope_stack.last()
                    && !scope
                        .node
                        .as_ref()
                        .is_some_and(|node| mat.node.parent().as_ref() != Some(node))
                {
                    let start = source
                        .byte_to_char_idx(source.floor_char_boundary(byte_range.start as usize));
                    let end =
                        source.byte_to_char_idx(source.ceil_char_boundary(byte_range.end as usize));
                    highlights.push((scope.highlight, start..end));
                }
            }
        }

        OverlayHighlights::Heterogenous { highlights }
    }

    /// Returns the byte ranges within `byte_range` that should be spell-checked, according to the
    /// `spellcheck.scm` query of every layer overlapping the range.
    pub fn spell_regions(
        &self,
        source: RopeSlice,
        loader: &Loader,
        byte_range: ops::Range<usize>,
    ) -> Vec<ops::Range<usize>> {
        let mut spell: Vec<ops::Range<usize>> = Vec::new();
        let mut nospell: Vec<ops::Range<usize>> = Vec::new();
        let mut query_iter = self.query_iter::<_, (), _>(
            source,
            |lang| loader.spellcheck_query(lang).map(|q| &q.query),
            byte_range.start as u32..byte_range.end as u32,
        );

        while let Some(event) = query_iter.next() {
            let QueryIterEvent::Match(mat) = event else {
                continue;
            };
            let spellcheck_query = loader
                .spellcheck_query(query_iter.current_language())
                .expect("language must have a spellcheck query to emit matches");

            let bytes = mat.node.byte_range();
            let region = bytes.start as usize..bytes.end as usize;
            let capture = Some(mat.capture);
            if capture == spellcheck_query.spell_capture {
                spell.push(region);
            } else if capture == spellcheck_query.nospell_capture {
                nospell.push(region);
            }
        }

        merge_regions(&mut spell);
        merge_regions(&mut nospell);
        subtract_regions(spell, &nospell, byte_range)
    }
}

/// Merges `regions` in place into sorted, disjoint ranges.
fn merge_regions(regions: &mut Vec<ops::Range<usize>>) {
    regions.sort_unstable_by_key(|region| region.start);
    let mut merged: Vec<ops::Range<usize>> = Vec::with_capacity(regions.len());
    for region in regions.drain(..) {
        match merged.last_mut() {
            Some(last) if region.start <= last.end => last.end = last.end.max(region.end),
            _ => merged.push(region),
        }
    }
    *regions = merged;
}

/// Subtracts the `holes` from `regions` (both sorted, disjoint), clamps the result to `bounds`, and
/// drops anything empty. Returns the surviving ranges in order.
fn subtract_regions(
    regions: Vec<ops::Range<usize>>,
    holes: &[ops::Range<usize>],
    bounds: ops::Range<usize>,
) -> Vec<ops::Range<usize>> {
    let mut result = Vec::new();
    let mut holes = holes.iter().peekable();
    for region in regions {
        let mut start = region.start.max(bounds.start);
        let end = region.end.min(bounds.end);
        while let Some(hole) = holes.peek() {
            if hole.end <= start {
                holes.next();
                continue;
            }
            if hole.start >= end {
                break;
            }
            if hole.start > start {
                result.push(start..hole.start);
            }
            start = hole.end;
            if start >= end {
                break;
            }
        }
        if start < end {
            result.push(start..end);
        }
    }
    result
}

/// Syntax highlighter adapted to the text layer's highlight IDs.
pub struct Highlighter<'a>(highlighter::Highlighter<'a, 'a, Loader>);

impl<'a> Highlighter<'a> {
    fn new(
        syntax: &'a tree_house::Syntax,
        source: RopeSlice<'a>,
        loader: &'a Loader,
        range: impl RangeBounds<u32>,
    ) -> Self {
        Self(highlighter::Highlighter::new(syntax, source, loader, range))
    }

    pub fn next_event_offset(&self) -> u32 {
        self.0.next_event_offset()
    }

    pub fn advance(
        &mut self,
    ) -> (
        HighlightEvent,
        impl ExactSizeIterator<Item = Highlight> + '_,
    ) {
        let (event, highlights) = self.0.advance();
        let event = match event {
            highlighter::HighlightEvent::Refresh => HighlightEvent::Refresh,
            highlighter::HighlightEvent::Push => HighlightEvent::Push,
        };
        (
            event,
            highlights.map(|highlight| Highlight::new(highlight.get())),
        )
    }
}

fn generate_edits(old_text: RopeSlice, changeset: &ChangeSet) -> Vec<InputEdit> {
    use editor_core::Operation::*;
    use tree_sitter::Point;

    let mut old_pos = 0;

    let mut edits = Vec::new();

    if changeset.changes().is_empty() {
        return edits;
    }

    let mut iter = changeset.changes().iter().peekable();

    // TODO; this is a lot easier with Change instead of Operation.
    while let Some(change) = iter.next() {
        let len = match change {
            Delete(i) | Retain(i) => *i,
            Insert(_) => 0,
        };
        let mut old_end = old_pos + len;

        match change {
            Retain(_) => {}
            Delete(_) => {
                let start_byte = old_text.char_to_byte_idx(old_pos) as u32;
                let old_end_byte = old_text.char_to_byte_idx(old_end) as u32;

                // deletion
                edits.push(InputEdit {
                    start_byte,               // old_pos to byte
                    old_end_byte,             // old_end to byte
                    new_end_byte: start_byte, // old_pos to byte
                    start_point: Point::ZERO,
                    old_end_point: Point::ZERO,
                    new_end_point: Point::ZERO,
                });
            }
            Insert(s) => {
                let start_byte = old_text.char_to_byte_idx(old_pos) as u32;

                // a subsequent delete means a replace, consume it
                if let Some(Delete(len)) = iter.peek() {
                    old_end = old_pos + len;
                    let old_end_byte = old_text.char_to_byte_idx(old_end) as u32;

                    iter.next();

                    // replacement
                    edits.push(InputEdit {
                        start_byte,                                // old_pos to byte
                        old_end_byte,                              // old_end to byte
                        new_end_byte: start_byte + s.len() as u32, // old_pos to byte + s.len()
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                } else {
                    // insert
                    edits.push(InputEdit {
                        start_byte,                                // old_pos to byte
                        old_end_byte: start_byte,                  // same
                        new_end_byte: start_byte + s.len() as u32, // old_pos + s.len()
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                }
            }
        }
        old_pos = old_end;
    }
    edits
}

#[derive(Debug)]
pub enum CapturedNode<'a> {
    Single(Node<'a>),
    /// Guaranteed to be not empty
    Grouped(Vec<Node<'a>>),
}

impl CapturedNode<'_> {
    pub fn start_byte(&self) -> usize {
        match self {
            Self::Single(n) => n.start_byte() as usize,
            Self::Grouped(ns) => ns[0].start_byte() as usize,
        }
    }

    pub fn end_byte(&self) -> usize {
        match self {
            Self::Single(n) => n.end_byte() as usize,
            Self::Grouped(ns) => ns.last().unwrap().end_byte() as usize,
        }
    }

    pub fn byte_range(&self) -> ops::Range<usize> {
        self.start_byte()..self.end_byte()
    }
}

#[derive(Debug)]
pub struct TextObjectQuery {
    query: Query,
}

impl TextObjectQuery {
    pub fn new(query: Query) -> Self {
        Self { query }
    }

    /// Run the query on the given node and return sub nodes which match given
    /// capture ("function.inside", "class.around", etc).
    ///
    /// Captures may contain multiple nodes by using quantifiers (+, *, etc),
    /// and support for this is partial and could use improvement.
    ///
    /// ```query
    /// (comment)+ @capture
    ///
    /// ; OR
    /// (
    ///   (comment)*
    ///   .
    ///   (function)
    /// ) @capture
    /// ```
    pub fn capture_nodes<'a>(
        &'a self,
        capture_name: &str,
        node: &Node<'a>,
        slice: RopeSlice<'a>,
    ) -> Option<impl Iterator<Item = CapturedNode<'a>> + use<'a>> {
        self.capture_nodes_any(&[capture_name], node, slice)
    }

    /// Find the first capture that exists out of all given `capture_names`
    /// and return sub nodes that match this capture.
    pub fn capture_nodes_any<'a>(
        &'a self,
        capture_names: &[&str],
        node: &Node<'a>,
        slice: RopeSlice<'a>,
    ) -> Option<impl Iterator<Item = CapturedNode<'a>> + use<'a>> {
        let capture = capture_names
            .iter()
            .find_map(|cap| self.query.get_capture(cap))?;

        let mut cursor = InactiveQueryCursor::new(0..u32::MAX, TREE_SITTER_MATCH_LIMIT)
            .execute_query(&self.query, node, RopeInput::new(slice));
        let capture_node = iter::from_fn(move || {
            let mat = cursor.next_match()?;
            Some(mat.nodes_for_capture(capture).cloned().collect())
        })
        .filter_map(move |nodes: Vec<_>| {
            if nodes.len() > 1 {
                Some(CapturedNode::Grouped(nodes))
            } else {
                nodes.into_iter().map(CapturedNode::Single).next()
            }
        });
        Some(capture_node)
    }
}

#[derive(Debug)]
pub struct TagQuery {
    pub query: Query,
}

pub fn pretty_print_tree<W: fmt::Write>(fmt: &mut W, node: Node) -> fmt::Result {
    if node.child_count() == 0 {
        if node_is_visible(&node) {
            write!(fmt, "({})", node.kind())
        } else {
            write!(fmt, "\"{}\"", format_anonymous_node_kind(node.kind()))
        }
    } else {
        pretty_print_tree_impl(fmt, &mut node.walk(), 0)
    }
}

fn node_is_visible(node: &Node) -> bool {
    node.is_named() && node.grammar().node_kind_is_visible(node.kind_id())
}

fn format_anonymous_node_kind(kind: &str) -> Cow<'_, str> {
    if kind.contains('"') || kind.contains('\\') {
        Cow::Owned(kind.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        Cow::Borrowed(kind)
    }
}

fn pretty_print_tree_impl<W: fmt::Write>(
    fmt: &mut W,
    cursor: &mut tree_sitter::TreeCursor,
    depth: usize,
) -> fmt::Result {
    let node = cursor.node();
    let visible = node_is_visible(&node);

    if visible {
        let indentation_columns = depth * 2;
        write!(fmt, "{:indentation_columns$}", "")?;

        if let Some(field_name) = cursor.field_name() {
            write!(fmt, "{}: ", field_name)?;
        }

        write!(fmt, "({}", node.kind())?;
    } else {
        write!(fmt, " \"{}\"", format_anonymous_node_kind(node.kind()))?;
    }

    // Handle children.
    if cursor.goto_first_child() {
        loop {
            if node_is_visible(&cursor.node()) {
                fmt.write_char('\n')?;
            }

            pretty_print_tree_impl(fmt, cursor, depth + 1)?;

            if !cursor.goto_next_sibling() {
                break;
            }
        }

        let moved = cursor.goto_parent();
        // The parent of the first child must exist, and must be `node`.
        debug_assert!(moved);
        debug_assert!(cursor.node() == node);
    }

    if visible {
        fmt.write_char(')')?;
    }

    Ok(())
}

/// Finds the child of `node` which contains the given byte range.
pub fn child_for_byte_range<'a>(node: &Node<'a>, range: ops::Range<u32>) -> Option<Node<'a>> {
    for child in node.children() {
        let child_range = child.byte_range();

        if range.start >= child_range.start && range.end <= child_range.end {
            return Some(child);
        }
    }

    None
}

#[derive(Debug)]
pub struct RainbowQuery {
    query: Query,
    include_children_patterns: HashSet<Pattern>,
    scope_capture: Option<Capture>,
    bracket_capture: Option<Capture>,
}

impl RainbowQuery {
    pub(crate) fn new(
        grammar: Grammar,
        source: &str,
    ) -> Result<Self, tree_sitter::query::ParseError> {
        let mut include_children_patterns = HashSet::default();

        let query = Query::new(grammar, source, |pattern, predicate| match predicate {
            UserPredicate::SetProperty {
                key: "rainbow.include-children",
                val,
            } => {
                if val.is_some() {
                    return Err(
                        "property 'rainbow.include-children' does not take an argument".into(),
                    );
                }
                include_children_patterns.insert(pattern);
                Ok(())
            }
            _ => Err(InvalidPredicateError::unknown(predicate)),
        })?;

        Ok(Self {
            include_children_patterns,
            scope_capture: query.get_capture("rainbow.scope"),
            bracket_capture: query.get_capture("rainbow.bracket"),
            query,
        })
    }
}

/// A syntax fold's source extent.
#[derive(Debug, Clone)]
pub struct FoldRange {
    /// Full captured region in document character indices.
    pub range: ops::Range<usize>,
}

impl FoldRange {
    fn new(source: RopeSlice, node: &Node) -> Self {
        let bytes = node.byte_range();
        Self {
            range: source.byte_to_char_idx(bytes.start as usize)
                ..source.byte_to_char_idx(bytes.end as usize),
        }
    }
}

/// Compiled syntax folding captures.
#[derive(Debug)]
pub struct FoldQuery {
    query: Query,
    capture: Option<Capture>,
}

impl FoldQuery {
    pub(crate) fn new(grammar: Grammar, source: &str) -> Result<Self> {
        let query = Query::new(grammar, source, |_, predicate| {
            Err(InvalidPredicateError::unknown(predicate))
        })?;
        Ok(Self {
            capture: query.get_capture("fold"),
            query,
        })
    }
}

#[derive(Debug)]
pub struct SpellcheckQuery {
    query: Query,
    /// `@spell`
    spell_capture: Option<Capture>,
    /// `@nospell`
    nospell_capture: Option<Capture>,
}

impl SpellcheckQuery {
    pub(crate) fn new(
        grammar: Grammar,
        source: &str,
    ) -> Result<Self, tree_sitter::query::ParseError> {
        let query = Query::new(grammar, source, |_, _| Ok(()))?;
        Ok(Self {
            spell_capture: query.get_capture("spell"),
            nospell_capture: query.get_capture("nospell"),
            query,
        })
    }
}

#[cfg(test)]
mod test {
    use std::sync::LazyLock;

    use super::*;
    use editor_core::{Rope, Transaction};

    static LOADER: LazyLock<Loader> =
        LazyLock::new(|| crate::loader::default_lang_loader(loader::syntax::Resources::default()));

    fn assert_shebang_interpreter(source: &str, expected: Option<&str>) {
        let source = Rope::from_str(source);
        let interpreter = shebang_interpreter(source.slice(..)).map(Cow::<str>::from);
        assert_eq!(interpreter.as_deref(), expected);
    }

    #[test]
    fn test_shebang_interpreter() {
        assert_shebang_interpreter("#!nu\n", Some("nu"));
        assert_shebang_interpreter("#!/usr/bin/env nu\n", Some("nu"));
        assert_shebang_interpreter("#!/usr/bin/env -S uv run python\n", Some("uv"));
        assert_shebang_interpreter("#!/bin/bash\n", Some("bash"));
        assert_shebang_interpreter(
            "#!/bin/bash\ncat <<'EOF'\n#!nix-shell -i python\nEOF\n",
            Some("bash"),
        );
        assert_shebang_interpreter("#! /usr/bin/python3\n", Some("python"));
        assert_shebang_interpreter("def main [] {}\n", None);
    }

    #[test]
    fn test_nix_shell_shebang_interpreter() {
        assert_shebang_interpreter(
            "#!/usr/bin/env nix-shell\n#!nix-shell -i nu -p nushell nh\n",
            Some("nu"),
        );
        assert_shebang_interpreter(
            "#!/usr/bin/env nix-shell\n#!nix-shell -p nushell nh -i nu\n",
            Some("nu"),
        );
        assert_shebang_interpreter("#!nix-shell -p bash -i bash\n", Some("bash"));
        assert_shebang_interpreter("#!nix-shell -i python3 -p python3\n", Some("python"));
        assert_shebang_interpreter(
            "#!/usr/bin/env nix\n#! nix shell github:tomberek/-#python3With.prettytable --command python\n",
            Some("python"),
        );
        assert_shebang_interpreter(
            "#!/usr/bin/env nix\n#! nix shell github:tomberek/-#perlWith.HTMLTokeParserSimple.LWP -c perl -x\n",
            Some("perl"),
        );
        assert_shebang_interpreter(
            "#!/usr/bin/env nix\n#! nix shell --impure --expr ``\n#! nix with (import (builtins.getFlake ''nixpkgs'') {});\n#! nix terraform.withPlugins (plugins: [ plugins.openstack ])\n#! nix ``\n#! nix --command bash\n",
            Some("bash"),
        );
    }

    #[test]
    fn nix_shell_language_detection_and_injections() {
        let script = Rope::from_str("#!/usr/bin/env nix-shell\n#!nix-shell -p nushell -i nu\n");
        let expected = LOADER.language_for_name("nu").unwrap();
        assert_eq!(
            LOADER.language_for_shebang(script.slice(..)),
            Some(expected)
        );
        assert_eq!(
            LOADER.language_for_shebang_marker(script.slice(..)),
            Some(expected)
        );
        let marker = Rope::from_str("nu");
        assert_eq!(
            LOADER.language_for_shebang_marker(marker.slice(..)),
            Some(expected)
        );
    }

    #[test]
    fn extensions_resolve_without_matching_filename_globs() {
        assert_eq!(
            LOADER.language_for_extension("rs"),
            LOADER.language_for_name("rust")
        );
        assert_eq!(
            LOADER.language_for_extension("py"),
            LOADER.language_for_name("python")
        );
        assert!(LOADER.language_for_extension("Cargo.toml").is_none());
        assert!(LOADER
            .language_for_extension("unknown-language-extension")
            .is_none());
    }

    #[test]
    fn syntax_construction_respects_the_supplied_parse_budget() {
        let source = Rope::from_str(&"fn example() {}\n".repeat(4096));
        let language = LOADER.language_for_name("rust").unwrap();
        assert!(matches!(
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::ZERO),
            Err(Error::Timeout)
        ));
        let syntax =
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::from_secs(10))
                .unwrap();
        assert_eq!(syntax.tree().root_node().end_byte() as usize, source.len());
    }

    #[test]
    fn test_textobject_queries() {
        let query_str = r#"
        (line_comment)+ @quantified_nodes
        ((line_comment)+) @quantified_nodes_grouped
        ((line_comment) (line_comment)) @multiple_nodes_grouped
        "#;
        let source = Rope::from_str(
            r#"
/// a comment on
/// multiple lines
        "#,
        );

        let language = LOADER.language_for_name("rust").unwrap();
        let grammar = LOADER.get_config(language).unwrap().grammar;
        let query = Query::new(grammar, query_str, |_, _| Ok(())).unwrap();
        let textobject = TextObjectQuery::new(query);
        let syntax =
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::from_secs(10))
                .unwrap();

        let root = syntax.tree().root_node();
        let test = |capture, range| {
            let matches: Vec<_> = textobject
                .capture_nodes(capture, &root, source.slice(..))
                .unwrap()
                .collect();

            assert_eq!(
                matches[0].byte_range(),
                range,
                "@{} expected {:?}",
                capture,
                range
            )
        };

        test("quantified_nodes", 1..37);
        test("quantified_nodes_grouped", 1..37);
        // TODO: the query for this works instead as
        // ```
        // ((line_comment) @capture (line_comment) @capture)
        // ```
        // The query used in this test case only captures the first line_comment node.
        // Determine if this behavior is intentional in tree-sitter.
        // test("multiple_nodes_grouped", 1..37);
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn test_merge_regions() {
        let merge = |regions: &[ops::Range<usize>]| {
            let mut regions = regions.to_vec();
            merge_regions(&mut regions);
            regions
        };
        assert!(merge(&[]).is_empty());
        // Sorted, with a gap preserved.
        assert_eq!(merge(&[3..5, 0..2]), [0..2, 3..5]);
        // Overlapping and adjacent ranges coalesce.
        assert_eq!(merge(&[0..3, 2..5]), [0..5]);
        assert_eq!(merge(&[0..2, 2..4]), [0..4]);
        // A range fully contained in another is absorbed.
        assert_eq!(merge(&[0..10, 3..5]), [0..10]);
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn test_subtract_regions() {
        // A hole punches a region in two.
        assert_eq!(subtract_regions(vec![0..10], &[3..5], 0..10), [0..3, 5..10]);
        // No holes: the region survives, clamped to the bounds.
        assert_eq!(subtract_regions(vec![0..10], &[], 0..10), [0..10]);
        assert_eq!(subtract_regions(vec![0..10], &[], 2..8), [2..8]);
        // Holes at the edges trim the region.
        assert_eq!(subtract_regions(vec![0..10], &[0..2, 8..10], 0..10), [2..8]);
        // A hole covering the whole region removes it.
        assert!(subtract_regions(vec![0..10], &[0..10], 0..10).is_empty());
        // Retain a hole that spans several regions, then advance past it for later prose.
        assert_eq!(
            subtract_regions(vec![0..5, 10..15, 20..30], &[2..12, 22..24], 1..27),
            [1..2, 12..15, 20..22, 24..27]
        );
    }

    #[test]
    fn test_spell_regions_markdown() {
        // Prose around an inline code span, plus a link with prose text but a URL destination.
        let source = Rope::from_str("Helo `code` [text](http://example.com)\n");
        let language = LOADER.language_for_name("markdown").unwrap();
        let syntax =
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::from_secs(10))
                .unwrap();
        let regions = syntax.spell_regions(source.slice(..), &LOADER, 0..source.len());

        let covered = |needle: &str| {
            let at = source.to_string().find(needle).unwrap();
            regions.iter().any(|region| region.contains(&at))
        };
        assert!(covered("Helo"), "prose is checked: {regions:?}");
        assert!(covered("text"), "visible link text is checked: {regions:?}");
        assert!(!covered("code"), "inline code is not checked: {regions:?}");
        assert!(
            !covered("example"),
            "link URLs are not checked: {regions:?}"
        );
    }

    #[test]
    fn test_spell_regions_injected_comment() {
        // The `comment` grammar is injected into Rust comments; its prose is checked while the
        // surrounding code is not.
        let source = Rope::from_str("// helo wrld\nfn main() {}\n");
        let language = LOADER.language_for_name("rust").unwrap();
        let syntax =
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::from_secs(10))
                .unwrap();
        let regions = syntax.spell_regions(source.slice(..), &LOADER, 0..source.len());

        let covered = |needle: &str| {
            let at = source.to_string().find(needle).unwrap();
            regions.iter().any(|region| region.contains(&at))
        };
        assert!(covered("helo"), "comment prose is checked: {regions:?}");
        assert!(!covered("fn"), "code is not checked: {regions:?}");
        assert!(!covered("main"), "code is not checked: {regions:?}");
    }

    #[test]
    fn test_input_edits() {
        use tree_sitter::{InputEdit, Point};

        let doc = Rope::from("hello world!\ntest 123");
        let transaction = Transaction::change(
            &doc,
            vec![(6, 11, Some("test".into())), (12, 17, None)].into_iter(),
        );
        let edits = generate_edits(doc.slice(..), transaction.changes());
        // transaction.apply(&mut state);

        assert_eq!(
            edits,
            &[
                InputEdit {
                    start_byte: 6,
                    old_end_byte: 11,
                    new_end_byte: 10,
                    start_point: Point::ZERO,
                    old_end_point: Point::ZERO,
                    new_end_point: Point::ZERO
                },
                InputEdit {
                    start_byte: 12,
                    old_end_byte: 17,
                    new_end_byte: 12,
                    start_point: Point::ZERO,
                    old_end_point: Point::ZERO,
                    new_end_point: Point::ZERO
                }
            ]
        );

        // Testing with the official example from tree-sitter
        let mut doc = Rope::from("fn test() {}");
        let transaction =
            Transaction::change(&doc, vec![(8, 8, Some("a: u32".into()))].into_iter());
        let edits = generate_edits(doc.slice(..), transaction.changes());
        transaction.apply(&mut doc);

        assert_eq!(doc, "fn test(a: u32) {}");
        assert_eq!(
            edits,
            &[InputEdit {
                start_byte: 8,
                old_end_byte: 8,
                new_end_byte: 14,
                start_point: Point::ZERO,
                old_end_point: Point::ZERO,
                new_end_point: Point::ZERO
            }]
        );
    }

    #[track_caller]
    fn assert_pretty_print(
        language_name: &str,
        source: &str,
        expected: &str,
        start: usize,
        end: usize,
    ) {
        let source = Rope::from_str(source);
        let language = LOADER.language_for_name(language_name).unwrap();
        let syntax =
            Syntax::new_with_timeout(source.slice(..), language, &LOADER, Duration::from_secs(10))
                .unwrap();

        let root = syntax
            .tree()
            .root_node()
            .descendant_for_byte_range(start as u32, end as u32)
            .unwrap();

        let mut output = String::new();
        pretty_print_tree(&mut output, root).unwrap();

        assert_eq!(expected, output);
    }

    #[test]
    fn test_pretty_print() {
        let source = r#"// Hello"#;
        assert_pretty_print("rust", source, "(line_comment \"//\")", 0, source.len());

        // A large tree should be indented with fields:
        let source = r#"fn main() {
            println!("Hello, World!");
        }"#;
        assert_pretty_print(
            "rust",
            source,
            concat!(
                "(function_item \"fn\"\n",
                "  name: (identifier)\n",
                "  parameters: (parameters \"(\" \")\")\n",
                "  body: (block \"{\"\n",
                "    (expression_statement\n",
                "      (macro_invocation\n",
                "        macro: (identifier) \"!\"\n",
                "        (token_tree \"(\"\n",
                "          (string_literal \"\\\"\"\n",
                "            (string_content) \"\\\"\") \")\")) \";\") \"}\"))",
            ),
            0,
            source.len(),
        );

        // Selecting a token should print just that token:
        let source = r#"fn main() {}"#;
        assert_pretty_print("rust", source, r#""fn""#, 0, 1);

        // Error nodes are printed as errors:
        let source = r#"}{"#;
        assert_pretty_print("rust", source, "(ERROR \"}\" \"{\")", 0, source.len());

        // Fields broken under unnamed nodes are determined correctly.
        // In the following source, `object` belongs to the `singleton_method`
        // rule but `name` and `body` belong to an unnamed helper `_method_rest`.
        // This can cause a bug with a pretty-printing implementation that
        // uses `Node::field_name_for_child` to determine field names but is
        // fixed when using `tree_sitter::TreeCursor::field_name`.
        let source = "def self.method_name
          true
        end";
        assert_pretty_print(
            "ruby",
            source,
            concat!(
                "(singleton_method \"def\"\n",
                "  object: (self) \".\"\n",
                "  name: (identifier)\n",
                "  body: (body_statement\n",
                "    (true)) \"end\")"
            ),
            0,
            source.len(),
        );
    }
}
