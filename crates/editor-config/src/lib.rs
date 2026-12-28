//! Editor settings, defaults, custom command definitions, and serialization.
//!
//! File discovery and merging belong to the application. Applying settings to
//! a running editor belongs to the editor runtime.

use ::clipboard::ClipboardProvider;

use std::{collections::HashSet, num::NonZeroU8, path::PathBuf, time::Duration};

use ::diagnostics::Severity;
use editor_core::{LineEnding, NATIVE_LINE_ENDING};
use language_config::{AutoPairConfig, IndentationHeuristic, SoftWrap, SpellingConfig};
pub use pane_layout::SplitStrategy;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use workspace::trust::ImplicitTrustLevel;

use ui_core::graphics::CursorKind;

mod commands;
mod diagnostics;
mod watch;
pub use commands::{CustomCommand, CustomCommands};
pub use diagnostics::{DiagnosticFilter, InlineDiagnosticsConfig};
pub use watch::WatchConfig;

pub const DEFAULT_AUTO_SAVE_DELAY: u64 = 3000;

/// Vertical guides at configured, one-based document columns.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct RulersConfig {
    pub columns: Vec<u16>,
    pub style: RulerStyle,
    #[serde(deserialize_with = "deserialize_ruler_character")]
    pub character: char,
}

impl Default for RulersConfig {
    fn default() -> Self {
        Self {
            columns: Vec::new(),
            style: RulerStyle::default(),
            character: '┊',
        }
    }
}

/// Whether rulers highlight columns or draw visible glyphs.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RulerStyle {
    #[default]
    Background,
    Glyph,
}

fn deserialize_ruler_character<'de, D>(deserializer: D) -> Result<char, D::Error>
where
    D: Deserializer<'de>,
{
    use editor_core::unicode::width::UnicodeWidthChar;

    let character = char::deserialize(deserializer)?;
    if character.width() != Some(1) {
        return Err(serde::de::Error::custom(
            "ruler character must occupy exactly one terminal column",
        ));
    }
    Ok(character)
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct DebuggerConfig {
    /// Show runtime values beside source in the selected paused frame.
    pub inline_values: bool,
}

impl Default for DebuggerConfig {
    fn default() -> Self {
        Self {
            inline_values: true,
        }
    }
}

fn deserialize_duration_millis<'de, D>(deserializer: D) -> Result<Duration, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let millis = u64::deserialize(deserializer)?;
    Ok(Duration::from_millis(millis))
}

fn serialize_duration_millis<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_u64(
        duration
            .as_millis()
            .try_into()
            .map_err(|_| serde::ser::Error::custom("duration value overflowed u64"))?,
    )
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct GutterConfig {
    /// Gutter Layout
    pub layout: Vec<GutterType>,
    /// Options specific to the "line-numbers" gutter
    pub line_numbers: GutterLineNumbersConfig,
}

impl Default for GutterConfig {
    fn default() -> Self {
        Self {
            layout: vec![
                GutterType::Diagnostics,
                GutterType::Spacer,
                GutterType::LineNumbers,
                GutterType::Spacer,
                GutterType::Diff,
            ],
            line_numbers: GutterLineNumbersConfig::default(),
        }
    }
}

impl From<Vec<GutterType>> for GutterConfig {
    fn from(x: Vec<GutterType>) -> Self {
        GutterConfig {
            layout: x,
            ..Default::default()
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "an array of gutter names or a detailed gutter configuration"
)]
enum GutterInput {
    Names(Vec<String>),
    Config(GutterConfig),
}

fn deserialize_gutter_seq_or_struct<'de, D>(deserializer: D) -> Result<GutterConfig, D::Error>
where
    D: Deserializer<'de>,
{
    match GutterInput::deserialize(deserializer)? {
        GutterInput::Names(names) => names
            .into_iter()
            .map(|name| name.parse().map_err(serde::de::Error::custom))
            .collect::<Result<Vec<_>, _>>()
            .map(Into::into),
        GutterInput::Config(config) => Ok(config),
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct GutterLineNumbersConfig {
    /// Minimum number of characters to use for line number gutter. Defaults to 3.
    pub min_width: usize,
}

impl Default for GutterLineNumbersConfig {
    fn default() -> Self {
        Self { min_width: 3 }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InlineBlameShow {
    /// Hide inline blame and skip automatic requests.
    Never,
    /// Show the inline blame on the cursor line
    CursorLine,
    /// Show inline blame on all visible lines
    AllLines,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct InlineBlameConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    /// How to show the inline blame
    pub show: InlineBlameShow,
    /// How the inline blame should look like and the information it includes
    pub format: String,
}

impl Default for InlineBlameConfig {
    fn default() -> Self {
        Self {
            border_style: BorderStyleOverride::Inherit,
            show: InlineBlameShow::Never,
            format: "{author}, {time-ago} • {title} • {commit}".to_owned(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct FilePickerConfig {
    /// IgnoreOptions
    /// Enables ignoring hidden files.
    /// Whether to hide hidden files in file picker and global search results. Defaults to true.
    pub hidden: bool,
    /// Enables following symlinks.
    /// Whether to follow symbolic links in file picker and file or directory completions. Defaults to true.
    pub follow_symlinks: bool,
    /// Hides symlinks that point into the current directory. Defaults to true.
    pub deduplicate_links: bool,
    /// Enables reading ignore files from parent directories. Defaults to true.
    pub parents: bool,
    /// Enables reading `.ignore` files.
    /// Whether to hide files listed in .ignore in file picker and global search results. Defaults to true.
    pub ignore: bool,
    /// Apply Git ignore rules only inside a Git repository. Defaults to true.
    pub require_git: bool,
    /// Enables reading `.gitignore` files.
    /// Whether to hide files listed in .gitignore in file picker and global search results. Defaults to true.
    pub git_ignore: bool,
    /// Enables reading global .gitignore, whose path is specified in git's config: `core.excludefile` option.
    /// Whether to hide files listed in global .gitignore in file picker and global search results. Defaults to true.
    pub git_global: bool,
    /// Enables reading `.git/info/exclude` files.
    /// Whether to hide files listed in .git/info/exclude in file picker and global search results. Defaults to true.
    pub git_exclude: bool,
    /// WalkBuilder options
    /// Maximum Depth to recurse directories in file picker and global search. Defaults to `None`.
    pub max_depth: Option<usize>,
}

impl Default for FilePickerConfig {
    fn default() -> Self {
        Self {
            hidden: true,
            follow_symlinks: true,
            deduplicate_links: true,
            parents: true,
            ignore: true,
            require_git: true,
            git_ignore: true,
            git_global: true,
            git_exclude: true,
            max_depth: None,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct FileExplorerConfig {
    /// IgnoreOptions
    /// Enables ignoring hidden files.
    /// Whether to hide hidden files in file explorer and global search results. Defaults to false.
    pub hidden: bool,
    /// Enables following symlinks.
    /// Whether to follow symbolic links in file picker and file or directory completions. Defaults to false.
    pub follow_symlinks: bool,
    /// Enables reading ignore files from parent directories. Defaults to false.
    pub parents: bool,
    /// Enables reading `.ignore` files.
    /// Whether to hide files listed in .ignore in file picker and global search results. Defaults to false.
    pub ignore: bool,
    /// Apply Git ignore rules only inside a Git repository. Defaults to true.
    pub require_git: bool,
    /// Enables reading `.gitignore` files.
    /// Whether to hide files listed in .gitignore in file picker and global search results. Defaults to false.
    pub git_ignore: bool,
    /// Enables reading global .gitignore, whose path is specified in git's config: `core.excludefile` option.
    /// Whether to hide files listed in global .gitignore in file picker and global search results. Defaults to false.
    pub git_global: bool,
    /// Enables reading `.git/info/exclude` files.
    /// Whether to hide files listed in .git/info/exclude in file picker and global search results. Defaults to false.
    pub git_exclude: bool,
}

fn serialize_alphabet<S>(alphabet: &[char], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let alphabet: String = alphabet.iter().collect();
    serializer.serialize_str(&alphabet)
}

fn deserialize_alphabet<'de, D>(deserializer: D) -> Result<Vec<char>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::de::Error;

    let str = String::deserialize(deserializer)?;
    let chars: Vec<_> = str.chars().collect();
    let unique_chars: HashSet<_> = chars.iter().copied().collect();
    if unique_chars.len() != chars.len() {
        return Err(<D::Error as Error>::custom(
            "jump-label-alphabet must contain unique characters",
        ));
    }
    Ok(chars)
}

impl Default for FileExplorerConfig {
    fn default() -> Self {
        Self {
            hidden: false,
            follow_symlinks: false,
            parents: false,
            ignore: false,
            require_git: true,
            git_ignore: false,
            git_global: false,
            git_exclude: false,
        }
    }
}

/// Border glyphs used by panels, popups, menus, and separators.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BorderStyle {
    None,
    Plain,
    #[default]
    Rounded,
    Double,
    Thick,
    QuadrantInside,
    QuadrantOutside,
}

/// A popup border preference that follows the editor default when omitted.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BorderStyleOverride {
    #[default]
    Inherit,
    #[serde(untagged)]
    Style(BorderStyle),
}

impl BorderStyleOverride {
    pub fn resolve(self, default: BorderStyle) -> BorderStyle {
        match self {
            Self::Inherit => default,
            Self::Style(style) => style,
        }
    }
}

/// Presentation settings shared by features whose only option is a popup border.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct PopupConfig {
    pub border_style: BorderStyleOverride,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct SplitsConfig {
    pub strategy: SplitStrategy,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct Config {
    /// Whether to show the welcome screen when Mitos starts without a file. Defaults to true.
    pub welcome_screen: bool,
    /// Restore when starting without file arguments. Defaults to detected workspaces.
    pub restore_session: Option<bool>,
    pub history: HistoryConfig,
    /// Shell to use for shell commands. Defaults to ["cmd", "/C"] on Windows and ["sh", "-c"] otherwise.
    pub shell: Vec<String>,
    /// Line number mode.
    pub line_number: LineNumber,
    #[serde(deserialize_with = "deserialize_gutter_seq_or_struct")]
    #[cfg_attr(feature = "json-schema", schemars(with = "GutterInput"))]
    pub gutters: GutterConfig,
    /// Automatic insertion of pairs to parentheses, brackets,
    /// etc. A custom `pairs` table maps opening to closing characters.
    /// Defaults to enabled with the built-in pairs.
    pub auto_pairs: AutoPairConfig,
    /// Set a global text_width
    pub text_width: usize,
    /// Time in milliseconds since last keypress before idle timers trigger.
    /// Used for various UI timeouts. Defaults to 250ms.
    #[serde(
        serialize_with = "serialize_duration_millis",
        deserialize_with = "deserialize_duration_millis"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "u64"))]
    pub idle_timeout: Duration,
    /// `true` if mitos should automatically add a line comment token if you're currently in a comment
    /// and press `enter`.
    pub continue_comments: bool,
    /// Whether to display infoboxes. Defaults to true.
    pub auto_info: bool,
    /// Delay in milliseconds before showing help for a pending key sequence.
    #[serde(
        serialize_with = "serialize_duration_millis",
        deserialize_with = "deserialize_duration_millis"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "u64"))]
    pub auto_info_delay: Duration,
    /// Whether to show icons in the user interface. Defaults to false.
    pub icons: bool,
    pub border_style: BorderStyle,
    pub info: PopupConfig,
    pub shell_output: PopupConfig,
    pub picker: PickerConfig,
    pub splits: SplitsConfig,
    pub file_picker: FilePickerConfig,
    pub file_explorer: FileExplorerConfig,
    /// Configuration of the statusline elements
    pub statusline: StatusLineConfig,
    /// Command-line space and visibility.
    pub command_line: CommandLineConfig,
    /// Search configuration.
    #[serde(default)]
    pub search: SearchConfig,
    pub lsp: LspConfig,
    pub debugger: DebuggerConfig,
    /// Ruler columns and the character used to draw them.
    pub rulers: RulersConfig,
    #[serde(default)]
    pub whitespace: WhitespaceConfig,
    /// Persistently display breadcrumb along the top of each view, below any bufferline.
    pub breadcrumb: BreadcrumbConfig,
    /// Vertical indent width guides.
    pub indent_guides: IndentGuidesConfig,
    pub soft_wrap: SoftWrap,
    /// labels characters used in jumpmode
    #[serde(
        serialize_with = "serialize_alphabet",
        deserialize_with = "deserialize_alphabet"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "String"))]
    pub jump_label_alphabet: Vec<char>,
    /// Show information about the commit that last changed a line.
    pub inline_blame: InlineBlameConfig,
    /// Spell checking: which dictionaries to use and how to filter tokens. Off by default (no
    /// dictionaries); languages can override this in `languages.toml`.
    pub spelling: SpellingConfig,
    pub buffer_picker: BufferPickerConfig,
    /// Workspace-trust configuration.
    pub workspace_trust: WorkspaceTrustConfig,
    /// Commands defined in the top-level `[commands]` configuration table.
    #[serde(skip)]
    pub commands: CustomCommands,
    /// Settings from the user's `[plugins.<name>.config]` tables, encoded as JSON.
    #[serde(skip)]
    pub plugin_settings: std::collections::BTreeMap<String, std::sync::Arc<str>>,
    pub scroll: ScrollConfig,
    pub mouse: MouseConfig,
    pub cursor: CursorConfig,
    pub completion: CompletionConfig,
    pub inline_completion: InlineCompletionConfig,
    pub format: FormatConfig,
    pub clipboard: ClipboardConfig,
    pub files: FilesConfig,
    pub diagnostics: DiagnosticsConfig,
    pub indent: IndentConfig,
    pub bufferline: BufferLineConfig,
    pub rainbow_brackets: RainbowBracketsConfig,
}

/// User-facing configuration for `[editor.workspace-trust]`.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct WorkspaceTrustConfig {
    /// What to trust implicitly without an explicit grant. See [`ImplicitTrustLevelConfig`].
    pub level: ImplicitTrustLevelConfig,
    /// Whether opening a file in an untrusted workspace surfaces the trust modal. The statusline
    /// `[⚠]` indicator is always shown either way; disabling the prompt is for users who would
    /// rather act explicitly via `:workspace-trust` than be interrupted. Defaults to `true`.
    pub prompt: bool,
    /// Glob patterns whose matching workspaces are implicitly trusted.
    pub trusted: Vec<String>,
}

impl Default for WorkspaceTrustConfig {
    fn default() -> Self {
        Self {
            level: ImplicitTrustLevelConfig::default(),
            prompt: true,
            trusted: Vec::new(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum ImplicitTrustLevelConfig {
    /// Don't trust anything implicitly — prompt for every new workspace.
    None,
    /// Trust Mitos-launched server processes (LSP and DAP) implicitly. Workspace-local config and
    /// git full-trust still require explicit `:workspace-trust`. This is the default — language
    /// servers are configured globally, so auto-starting them in fresh workspaces matches user
    /// expectations while the workspace-controlled `.mitos/` config still requires opt-in.
    #[default]
    Servers,
    /// Trust everything implicitly. Explicit excludes still win.
    Insecure,
}

impl From<ImplicitTrustLevelConfig> for ImplicitTrustLevel {
    fn from(v: ImplicitTrustLevelConfig) -> Self {
        match v {
            ImplicitTrustLevelConfig::None => ImplicitTrustLevel::None,
            ImplicitTrustLevelConfig::Servers => ImplicitTrustLevel::Servers,
            ImplicitTrustLevelConfig::Insecure => ImplicitTrustLevel::Insecure,
        }
    }
}

impl From<&WorkspaceTrustConfig> for workspace::trust::Config {
    fn from(v: &WorkspaceTrustConfig) -> Self {
        Self {
            level: v.level.into(),
            prompt: v.prompt,
            trusted_globs: workspace::trust::build_trusted_globs(&v.trusted),
        }
    }
}

impl Config {
    pub fn code_action_hint(&self) -> bool {
        self.gutters.layout.contains(&GutterType::CodeActionHint)
            || self
                .statusline
                .left
                .contains(&StatusLineElement::CodeActionHint)
            || self
                .statusline
                .right
                .contains(&StatusLineElement::CodeActionHint)
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Clone)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BreadcrumbConfig {
    pub enable: bool,
    pub path: BreadcrumbPathOptions,
    pub separator: String,
}

impl Default for BreadcrumbConfig {
    fn default() -> Self {
        Self {
            enable: false,
            path: BreadcrumbPathOptions::default(),
            separator: " > ".into(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum BreadcrumbPathOptions {
    #[default]
    Full,
    File,
    None,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct PickerConfig {
    pub layout: PickerLayout,
    /// Show shortcuts for picker-specific actions.
    pub show_keybindings: bool,
}

impl Default for PickerConfig {
    fn default() -> Self {
        Self {
            layout: PickerLayout::default(),
            show_keybindings: true,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PickerLayout {
    /// Fill the available area on narrow terminals and use margins on wider ones.
    #[default]
    Auto,
    /// Always center the picker with margins around it.
    Centered,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Clone, Copy)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BufferPickerConfig {
    pub start_position: PickerStartPosition,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum PickerStartPosition {
    #[default]
    Current,
    Previous,
}

impl PickerStartPosition {
    #[must_use]
    pub fn is_previous(self) -> bool {
        matches!(self, Self::Previous)
    }

    #[must_use]
    pub fn is_current(self) -> bool {
        matches!(self, Self::Current)
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Eq, PartialOrd, Ord)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct SmartTabConfig {
    pub enable: bool,
    pub supersede_menu: bool,
}

impl Default for SmartTabConfig {
    fn default() -> Self {
        SmartTabConfig {
            enable: true,
            supersede_menu: false,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspConfig {
    pub enable: bool,
    /// Workspace-relative ceilings for language-server root discovery.
    pub workspace_roots: Vec<PathBuf>,
    pub progress: LspProgressConfig,
    pub messages: LspMessagesConfig,
    pub hover: PopupConfig,
    pub code_actions: PopupConfig,
    pub signature_help: LspSignatureHelpConfig,
    pub inlay_hints: LspInlayHintsConfig,
    pub document_highlight: LspDocumentHighlightConfig,
    /// Automatically mirror edits to names linked by the language server.
    pub linked_editing: bool,
    pub color_swatches: LspColorSwatchesConfig,
    pub code_lenses: LspCodeLensesConfig,
    /// Refine syntax highlighting with language-server symbol information.
    pub semantic_tokens: LspSemanticTokensConfig,
    pub completion: LspCompletionConfig,
    pub references: LspReferencesConfig,
}

impl Default for LspConfig {
    fn default() -> Self {
        Self {
            enable: true,
            workspace_roots: Vec::new(),
            progress: LspProgressConfig::default(),
            messages: LspMessagesConfig::default(),
            hover: PopupConfig::default(),
            code_actions: PopupConfig::default(),
            signature_help: LspSignatureHelpConfig::default(),
            inlay_hints: LspInlayHintsConfig::default(),
            document_highlight: LspDocumentHighlightConfig::default(),
            linked_editing: true,
            color_swatches: LspColorSwatchesConfig::default(),
            code_lenses: LspCodeLensesConfig::default(),
            semantic_tokens: LspSemanticTokensConfig::default(),
            completion: LspCompletionConfig::default(),
            references: LspReferencesConfig::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspSemanticTokensConfig {
    pub enable: bool,
}

impl Default for LspSemanticTokensConfig {
    fn default() -> Self {
        Self { enable: true }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspProgressConfig {
    pub enable: bool,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspMessagesConfig {
    pub enable: bool,
}

impl Default for LspMessagesConfig {
    fn default() -> Self {
        Self { enable: true }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspSignatureHelpConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    pub auto_trigger: bool,
    pub show_documentation: bool,
}

impl Default for LspSignatureHelpConfig {
    fn default() -> Self {
        Self {
            border_style: BorderStyleOverride::Inherit,
            auto_trigger: true,
            show_documentation: true,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspInlayHintsConfig {
    pub enable: bool,
    pub length_limit: Option<NonZeroU8>,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspDocumentHighlightConfig {
    pub auto_trigger: bool,
}

impl Default for LspDocumentHighlightConfig {
    fn default() -> Self {
        Self { auto_trigger: true }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspColorSwatchesConfig {
    pub enable: bool,
}

impl Default for LspColorSwatchesConfig {
    fn default() -> Self {
        Self { enable: true }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspCodeLensesConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    pub enable: bool,
}

impl Default for LspCodeLensesConfig {
    fn default() -> Self {
        Self {
            border_style: BorderStyleOverride::Inherit,
            enable: true,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspCompletionConfig {
    pub snippets: bool,
}

impl Default for LspCompletionConfig {
    fn default() -> Self {
        Self { snippets: true }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct LspReferencesConfig {
    pub include_declaration: bool,
}

impl Default for LspReferencesConfig {
    fn default() -> Self {
        Self {
            include_declaration: true,
        }
    }
}

/// A TOML value that is either `"none"` or a value of type `T`.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum OptionToml<T> {
    None,
    #[serde(untagged)]
    Some(T),
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct SearchConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    /// Smart case: Case insensitive searching unless pattern contains upper case characters. Defaults to true.
    pub smart_case: bool,
    /// Whether search and change navigation wrap at document boundaries. Defaults to true.
    pub wrap_around: bool,
    /// Maximum counted matches. The time budget still applies with `"none"`.
    pub max_matches: OptionToml<usize>,
    /// When to highlight other matches in the current buffer.
    pub highlight: SearchHighlightMode,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SearchHighlightMode {
    /// Highlight while typing a search and after running it.
    Persistent,
    /// Highlight only while typing in the buffer search prompt.
    #[default]
    Preview,
    /// Only show the search's selection.
    Off,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct CommandLineConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    pub show: CommandLineShow,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CommandLineShow {
    /// Reserve a row below the statusline.
    #[default]
    Always,
    /// Overlay prompts, messages, and indicators on the bottom statusline.
    Auto,
}

impl CommandLineConfig {
    /// Number of rows reserved below the statusline, even while idle.
    pub fn reserved_height(self) -> u16 {
        u16::from(self.show == CommandLineShow::Always)
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct StatusLineConfig {
    /// Show one statusline for the focused view instead of one per view.
    pub global: bool,
    pub left: Vec<StatusLineElement>,
    pub right: Vec<StatusLineElement>,
    pub separator: String,
    pub mode: ModeConfig,
    pub diagnostics: Vec<Severity>,
    pub workspace_diagnostics: Vec<Severity>,
}

impl Default for StatusLineConfig {
    fn default() -> Self {
        use StatusLineElement as E;

        Self {
            global: false,
            left: vec![
                E::Mode,
                E::Activity,
                E::FileName,
                E::ReadOnlyIndicator,
                E::FileModificationIndicator,
                E::Branch,
                E::DebugSession,
            ],
            right: vec![
                E::Diagnostics,
                E::Selections,
                E::Register,
                E::SearchPosition,
                E::Spinner,
                E::FileType,
                E::Position,
                E::FileEncoding,
            ],
            separator: String::from("│"),
            mode: ModeConfig::default(),
            diagnostics: vec![Severity::Warning, Severity::Error],
            workspace_diagnostics: vec![Severity::Warning, Severity::Error],
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct ModeConfig {
    pub color: bool,
    pub normal: String,
    pub insert: String,
    pub select: String,
}

impl Default for ModeConfig {
    fn default() -> Self {
        Self {
            color: false,
            normal: String::from("NOR"),
            insert: String::from("INS"),
            select: String::from("SEL"),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatusLineElement {
    /// Workspace labels supplied by plugins.
    Plugins,
    /// Progress of explicitly requested user actions.
    Activity,
    /// The editor mode (Normal, Insert, Visual/Selection)
    Mode,

    /// The LSP activity spinner
    Spinner,

    /// The file basename (the leaf of the open file's path)
    FileBaseName,

    /// The relative file path
    FileName,

    /// The file absolute path
    FileAbsolutePath,

    // The file modification indicator
    FileModificationIndicator,

    /// An indicator that shows `"[readonly]"` when a file cannot be written
    ReadOnlyIndicator,

    /// The file encoding
    FileEncoding,

    /// The file line endings (CRLF or LF)
    FileLineEnding,

    /// The file indentation style
    FileIndentStyle,

    /// The file type (language ID or "text")
    FileType,

    /// A summary of the number of errors and warnings
    Diagnostics,

    /// A summary of the number of errors and warnings on file and workspace
    WorkspaceDiagnostics,

    /// The number of selections (cursors)
    Selections,

    /// The number of characters currently in primary selection
    PrimarySelectionLength,

    /// The cursor position
    Position,

    /// The separator string
    Separator,

    /// The cursor position as a percent of the total file
    PositionPercentage,

    /// The total line numbers of the current file
    TotalLineNumbers,

    /// A single space
    Spacer,

    /// The current branch name, or detached commit hash
    Branch,

    /// Indicator for selected register
    Register,

    /// Search match position and count.
    SearchPosition,

    /// The base of current working directory
    CurrentWorkingDirectory,

    /// Indicator for when code actions are available
    CodeActionHint,

    /// Selected debugging session, its state, and the total session count
    DebugSession,
}

impl StatusLineElement {
    /// The name used in statusline configuration and theme scopes.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::Mode => "mode",
            Self::Spinner => "spinner",
            Self::FileBaseName => "file-base-name",
            Self::FileName => "file-name",
            Self::FileAbsolutePath => "file-absolute-path",
            Self::FileModificationIndicator => "file-modification-indicator",
            Self::ReadOnlyIndicator => "read-only-indicator",
            Self::FileEncoding => "file-encoding",
            Self::FileLineEnding => "file-line-ending",
            Self::FileIndentStyle => "file-indent-style",
            Self::FileType => "file-type",
            Self::Diagnostics => "diagnostics",
            Self::WorkspaceDiagnostics => "workspace-diagnostics",
            Self::Selections => "selections",
            Self::PrimarySelectionLength => "primary-selection-length",
            Self::Position => "position",
            Self::Separator => "separator",
            Self::PositionPercentage => "position-percentage",
            Self::TotalLineNumbers => "total-line-numbers",
            Self::Spacer => "spacer",
            Self::Branch => "branch",
            Self::Register => "register",
            Self::SearchPosition => "search-position",
            Self::CurrentWorkingDirectory => "current-working-directory",
            Self::CodeActionHint => "code-action-hint",
            Self::DebugSession => "debug-session",
        }
    }
}

/// Cursor shapes for each editor mode.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CursorShapeConfig {
    pub normal: CursorKind,
    pub select: CursorKind,
    pub insert: CursorKind,
}

/// bufferline render modes
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BufferLine {
    /// Don't render bufferline
    #[default]
    Never,
    /// Always render
    Always,
    /// Only if multiple buffers are open
    Multiple,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineNumber {
    /// Show absolute line number
    Absolute,

    /// If focused and in normal/select mode, show relative line number to the primary cursor.
    /// If unfocused or in insert mode, show absolute line number.
    Relative,
}

impl std::str::FromStr for LineNumber {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "absolute" | "abs" => Ok(Self::Absolute),
            "relative" | "rel" => Ok(Self::Relative),
            _ => anyhow::bail!("Line number can only be `absolute` or `relative`."),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GutterType {
    /// Show diagnostics and other features like breakpoints
    Diagnostics,
    /// Show line numbers
    LineNumbers,
    /// Show one blank space
    Spacer,
    /// Highlight local changes
    Diff,
    /// Indicator for when code actions are available
    CodeActionHint,
}

impl std::str::FromStr for GutterType {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "diagnostics" => Ok(Self::Diagnostics),
            "spacer" => Ok(Self::Spacer),
            "line-numbers" => Ok(Self::LineNumbers),
            "diff" => Ok(Self::Diff),
            "code-action-hint" => Ok(Self::CodeActionHint),
            _ => anyhow::bail!(
                "Gutter type can only be `diagnostics`, `spacer`, `line-numbers` or `diff`."
            ),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhitespaceConfig {
    pub render: WhitespaceRender,
    pub characters: WhitespaceCharacters,
}

impl Default for WhitespaceConfig {
    fn default() -> Self {
        Self {
            render: WhitespaceRender::Basic(WhitespaceRenderValue::Trailing),
            characters: WhitespaceCharacters::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, rename_all = "kebab-case", deny_unknown_fields)]
pub enum WhitespaceRender {
    Basic(WhitespaceRenderValue),
    Specific {
        default: Option<WhitespaceRenderValue>,
        space: Option<WhitespaceRenderValue>,
        nbsp: Option<WhitespaceRenderValue>,
        nnbsp: Option<WhitespaceRenderValue>,
        tab: Option<WhitespaceRenderValue>,
        newline: Option<WhitespaceRenderValue>,
    },
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WhitespaceRenderValue {
    None,
    /// Show this kind of whitespace only at the end of a document line.
    Trailing,
    // TODO
    // Selection,
    All,
}

impl WhitespaceRender {
    pub fn space(&self) -> WhitespaceRenderValue {
        match *self {
            Self::Basic(val) => val,
            Self::Specific { default, space, .. } => {
                space.or(default).unwrap_or(WhitespaceRenderValue::None)
            }
        }
    }
    pub fn nbsp(&self) -> WhitespaceRenderValue {
        match *self {
            Self::Basic(val) => val,
            Self::Specific { default, nbsp, .. } => {
                nbsp.or(default).unwrap_or(WhitespaceRenderValue::None)
            }
        }
    }
    pub fn nnbsp(&self) -> WhitespaceRenderValue {
        match *self {
            Self::Basic(val) => val,
            Self::Specific { default, nnbsp, .. } => {
                nnbsp.or(default).unwrap_or(WhitespaceRenderValue::None)
            }
        }
    }
    pub fn tab(&self) -> WhitespaceRenderValue {
        match *self {
            Self::Basic(val) => val,
            Self::Specific { default, tab, .. } => {
                tab.or(default).unwrap_or(WhitespaceRenderValue::None)
            }
        }
    }
    pub fn newline(&self) -> WhitespaceRenderValue {
        match *self {
            Self::Basic(val) => val,
            Self::Specific {
                default, newline, ..
            } => newline.or(default).unwrap_or(WhitespaceRenderValue::None),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AutoSave {
    /// Auto save after a delay in milliseconds. Defaults to disabled.
    #[serde(default)]
    pub after_delay: AutoSaveAfterDelay,
    /// Auto save on focus lost. Defaults to false.
    #[serde(default)]
    pub focus_lost: bool,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutoSaveAfterDelay {
    #[serde(default)]
    /// Enable auto save after delay. Defaults to false.
    pub enable: bool,
    #[serde(default = "default_auto_save_delay")]
    /// Time delay in milliseconds. Defaults to [DEFAULT_AUTO_SAVE_DELAY].
    pub timeout: u64,
}

impl Default for AutoSaveAfterDelay {
    fn default() -> Self {
        Self {
            enable: false,
            timeout: DEFAULT_AUTO_SAVE_DELAY,
        }
    }
}

fn default_auto_save_delay() -> u64 {
    DEFAULT_AUTO_SAVE_DELAY
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields, rename_all = "kebab-case")]
enum AutoSaveToml {
    EnableFocusLost(bool),
    AutoSave(AutoSave),
}

fn deserialize_auto_save<'de, D>(deserializer: D) -> Result<AutoSave, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match AutoSaveToml::deserialize(deserializer)? {
        AutoSaveToml::EnableFocusLost(focus_lost) => Ok(AutoSave {
            focus_lost,
            ..Default::default()
        }),
        AutoSaveToml::AutoSave(auto_save) => Ok(auto_save),
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhitespaceCharacters {
    pub space: char,
    pub nbsp: char,
    pub nnbsp: char,
    pub tab: char,
    pub tabpad: char,
    pub tabend: Option<char>,
    pub newline: char,
}

impl Default for WhitespaceCharacters {
    fn default() -> Self {
        Self {
            space: '·',   // U+00B7
            nbsp: '⍽',    // U+237D
            nnbsp: '␣',   // U+2423
            tab: '→',     // U+2192
            newline: '⏎', // U+23CE
            tabpad: ' ',
            tabend: None,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct IndentGuidesConfig {
    pub render: bool,
    pub character: char,
    pub skip_levels: u8,
}

impl Default for IndentGuidesConfig {
    fn default() -> Self {
        Self {
            skip_levels: 0,
            render: false,
            character: '│',
        }
    }
}

/// Line ending configuration.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEndingConfig {
    /// The platform's native line ending.
    ///
    /// `crlf` on Windows, otherwise `lf`.
    #[default]
    Native,
    /// Line feed.
    LF,
    /// Carriage return followed by line feed.
    Crlf,
    /// Form feed.
    #[cfg(feature = "unicode-lines")]
    FF,
    /// Carriage return.
    #[cfg(feature = "unicode-lines")]
    CR,
    /// Next line.
    #[cfg(feature = "unicode-lines")]
    Nel,
}

impl From<LineEndingConfig> for LineEnding {
    fn from(line_ending: LineEndingConfig) -> Self {
        match line_ending {
            LineEndingConfig::Native => NATIVE_LINE_ENDING,
            LineEndingConfig::LF => LineEnding::LF,
            LineEndingConfig::Crlf => LineEnding::Crlf,
            #[cfg(feature = "unicode-lines")]
            LineEndingConfig::FF => LineEnding::FF,
            #[cfg(feature = "unicode-lines")]
            LineEndingConfig::CR => LineEnding::CR,
            #[cfg(feature = "unicode-lines")]
            LineEndingConfig::Nel => LineEnding::Nel,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct WordCompletion {
    pub enable: bool,
    pub trigger_length: NonZeroU8,
}

impl Default for WordCompletion {
    fn default() -> Self {
        Self {
            enable: true,
            trigger_length: NonZeroU8::new(7).unwrap(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            welcome_screen: true,
            restore_session: None,
            history: HistoryConfig::default(),
            shell: if cfg!(windows) {
                vec!["cmd".to_owned(), "/C".to_owned()]
            } else {
                vec!["sh".to_owned(), "-c".to_owned()]
            },
            line_number: LineNumber::Absolute,
            gutters: GutterConfig::default(),
            auto_pairs: AutoPairConfig::default(),
            text_width: 80,
            idle_timeout: Duration::from_millis(250),
            continue_comments: true,
            auto_info: true,
            auto_info_delay: Duration::ZERO,
            icons: false,
            border_style: BorderStyle::default(),
            info: PopupConfig::default(),
            shell_output: PopupConfig::default(),
            picker: PickerConfig::default(),
            splits: SplitsConfig::default(),
            file_picker: FilePickerConfig::default(),
            file_explorer: FileExplorerConfig::default(),
            statusline: StatusLineConfig::default(),
            command_line: CommandLineConfig::default(),
            search: SearchConfig::default(),
            lsp: LspConfig::default(),
            debugger: DebuggerConfig::default(),
            rulers: RulersConfig::default(),
            whitespace: WhitespaceConfig::default(),
            breadcrumb: BreadcrumbConfig::default(),
            indent_guides: IndentGuidesConfig::default(),
            soft_wrap: SoftWrap {
                enable: Some(false),
                ..SoftWrap::default()
            },
            jump_label_alphabet: ('a'..='z').collect(),
            inline_blame: InlineBlameConfig::default(),
            spelling: SpellingConfig::default(),
            buffer_picker: BufferPickerConfig::default(),
            workspace_trust: WorkspaceTrustConfig::default(),
            commands: CustomCommands::default(),
            plugin_settings: Default::default(),
            scroll: ScrollConfig::default(),
            mouse: MouseConfig::default(),
            cursor: CursorConfig::default(),
            completion: CompletionConfig::default(),
            inline_completion: InlineCompletionConfig::default(),
            format: FormatConfig::default(),
            clipboard: ClipboardConfig::default(),
            files: FilesConfig::default(),
            diagnostics: DiagnosticsConfig::default(),
            indent: IndentConfig::default(),
            bufferline: BufferLineConfig::default(),
            rainbow_brackets: RainbowBracketsConfig::default(),
        }
    }
}

impl SearchConfig {
    pub fn match_limit(&self) -> Option<usize> {
        match self.max_matches {
            OptionToml::None => None,
            OptionToml::Some(limit) => Some(limit),
        }
    }
}

impl StatusLineConfig {
    pub fn shows_search_position(&self) -> bool {
        self.left.contains(&StatusLineElement::SearchPosition)
            || self.right.contains(&StatusLineElement::SearchPosition)
    }
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            border_style: BorderStyleOverride::Inherit,
            wrap_around: true,
            smart_case: true,
            max_matches: OptionToml::Some(100),
            highlight: SearchHighlightMode::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Eq, PartialOrd, Ord)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct AutoReloadConfig {
    pub enable: bool,
    pub prompt_if_modified: bool,
    /// Poll for changes to files outside the watched workspace
    pub poll: AutoReloadPoll,
}

impl Default for AutoReloadConfig {
    fn default() -> Self {
        AutoReloadConfig {
            enable: true,
            prompt_if_modified: true,
            poll: AutoReloadPoll::default(),
        }
    }
}

/// Configuration for polling unwatched files for external changes
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Eq, PartialOrd, Ord)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct AutoReloadPoll {
    /// Enable polling for files outside the watched workspace
    pub enable: bool,
    /// Polling interval in milliseconds (default: 30000). This is only a backstop:
    /// unwatched files are normally re-checked when the terminal regains focus.
    pub interval: u64,
}

impl Default for AutoReloadPoll {
    fn default() -> Self {
        AutoReloadPoll {
            enable: true,
            interval: 30000,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct ScrollConfig {
    /// Padding to keep between the edge of the screen and the cursor when scrolling. Defaults to 5.
    pub padding: usize,
    /// Number of lines to scroll at once. Defaults to 3
    pub wheel_lines: isize,
    /// animate scrolling (default false)
    pub smooth: bool,
    /// Duration of a smooth scroll animation in milliseconds. Defaults to 180; 0 jumps immediately.
    #[serde(
        serialize_with = "serialize_duration_millis",
        deserialize_with = "deserialize_duration_millis"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "u64"))]
    pub animation_duration: Duration,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        Self {
            padding: 5,
            wheel_lines: 3,
            smooth: false,
            animation_duration: Duration::from_millis(180),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct MouseConfig {
    /// Mouse support. Defaults to true.
    pub enable: bool,
    /// Which register to use for mouse yank.
    pub yank_register: char,
    /// Middle click paste support. Defaults to true.
    pub middle_click_paste: bool,
}

impl Default for MouseConfig {
    fn default() -> Self {
        Self {
            enable: true,
            yank_register: '*',
            middle_click_paste: true,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct CursorConfig {
    /// Highlight the lines cursors are currently on. Defaults to false.
    pub highlight_line: bool,
    /// Highlight the columns cursors are currently on. Defaults to false.
    pub highlight_column: bool,
    /// How to render the active primary block cursor. Defaults to software.
    pub block_rendering: BlockCursorRendering,
    /// Color source for the native editor cursor. Defaults to terminal.
    pub native_color: NativeCursorColor,
    /// Shape for cursor in each mode
    pub shape: CursorShapeConfig,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeCursorColor {
    /// Keep the terminal's cursor color.
    #[default]
    Terminal,
    /// Use the primary cursor background from the editor theme when supported.
    Theme,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockCursorRendering {
    /// Draw the block with the editor theme's cursor colors.
    #[default]
    Software,
    /// Use the terminal's block cursor.
    Native,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct CompletionConfig {
    /// Popup border glyphs; inherit the editor border style by default.
    pub border_style: BorderStyleOverride,
    /// Offer user-defined snippets without requiring a language server.
    pub snippets: bool,
    /// Automatic auto-completion, automatically pop up without user trigger. Defaults to true.
    pub auto_trigger: bool,
    /// Configures completion of words from open buffers.
    /// Defaults to enabled with a trigger length of 7.
    pub word: WordCompletion,
    /// Time in milliseconds after typing a word character before auto completions
    /// are shown, set to 5 for instant. Defaults to 250ms.
    #[serde(
        serialize_with = "serialize_duration_millis",
        deserialize_with = "deserialize_duration_millis"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "u64"))]
    pub trigger_delay: Duration,
    /// Whether to insert the completion suggestion on hover. Defaults to true.
    pub preview_insert: bool,
    pub trigger_length: u8,
    /// Whether to instruct the LSP to replace the entire word when applying a completion
    /// or to only insert new text
    pub replace: bool,
    pub path: PathCompletionConfig,
}

impl Default for CompletionConfig {
    fn default() -> Self {
        Self {
            border_style: BorderStyleOverride::Inherit,
            snippets: true,
            auto_trigger: true,
            word: WordCompletion::default(),
            trigger_delay: Duration::from_millis(250),
            preview_insert: true,
            trigger_length: 2,
            replace: false,
            path: PathCompletionConfig::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct InlineCompletionConfig {
    /// Delay after editing before requesting ghost text.
    #[serde(
        serialize_with = "serialize_duration_millis",
        deserialize_with = "deserialize_duration_millis"
    )]
    #[cfg_attr(feature = "json-schema", schemars(with = "u64"))]
    pub trigger_delay: Duration,
    /// Request ghost text automatically in insert mode.
    pub auto_trigger: bool,
}

impl Default for InlineCompletionConfig {
    fn default() -> Self {
        Self {
            trigger_delay: Duration::from_millis(150),
            auto_trigger: true,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct FormatConfig {
    /// Automatic formatting on save. Defaults to true.
    pub on_save: bool,
    /// Format server-provided trigger characters while typing. Defaults to false.
    pub on_type: bool,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            on_save: true,
            on_type: false,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct ClipboardConfig {
    /// Default register used for yank/paste. Defaults to '"'
    pub default_yank_register: char,
    // Set to override the default clipboard provider
    pub provider: ClipboardProvider,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            default_yank_register: '"',
            provider: ClipboardProvider::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct HistoryConfig {
    /// Keep recent search patterns across editor runs.
    pub search: bool,
    /// Keep recent command lines across editor runs.
    pub commands: bool,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            search: true,
            commands: false,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct FilesConfig {
    /// Remember recent files and their cursor positions across runs.
    pub history: bool,
    /// Keep bounded undo history for files written to disk.
    pub persistent_undo: bool,
    /// Keep local drafts of unsaved file edits. Enabled by default.
    pub recover_unsaved: Option<bool>,
    /// Automatic save on focus lost and/or after delay.
    /// Time delay in milliseconds since last edit after which auto save timer triggers.
    /// Time delay defaults to false with 3000ms delay. Focus lost defaults to false.
    #[serde(deserialize_with = "deserialize_auto_save")]
    #[cfg_attr(feature = "json-schema", schemars(with = "AutoSaveToml"))]
    pub auto_save: AutoSave,
    /// Which line ending to choose for new documents. Defaults to `native`. i.e. `crlf` on Windows, otherwise `lf`.
    pub default_line_ending: LineEndingConfig,
    /// Whether to read settings from [EditorConfig](https://editorconfig.org) files. Defaults to
    /// `true`.
    pub editor_config: bool,
    pub reload: AutoReloadConfig,
    pub watch: WatchConfig,
    pub save: SaveConfig,
}

impl Default for FilesConfig {
    fn default() -> Self {
        Self {
            history: true,
            persistent_undo: false,
            recover_unsaved: None,
            auto_save: AutoSave::default(),
            default_line_ending: LineEndingConfig::default(),
            editor_config: true,
            reload: AutoReloadConfig::default(),
            watch: WatchConfig::default(),
            save: SaveConfig::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct SaveConfig {
    /// Whether to automatically insert a trailing line-ending on write if missing. Defaults to `true`.
    pub insert_final_newline: bool,
    /// Whether to use atomic operations to write documents to disk.
    /// This prevents data loss if the editor is interrupted while writing the file, but may
    /// confuse some file watching/hot reloading programs. Defaults to `true`.
    pub atomic: bool,
    /// Whether to automatically remove all trailing line-endings after the final one on write.
    /// Defaults to `false`.
    pub trim_final_newlines: bool,
    /// Whether to automatically remove all whitespace characters preceding line-endings on write.
    /// Defaults to `false`.
    pub trim_trailing_whitespace: bool,
}

impl Default for SaveConfig {
    fn default() -> Self {
        Self {
            insert_final_newline: true,
            atomic: true,
            trim_final_newlines: false,
            trim_trailing_whitespace: false,
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct DiagnosticsConfig {
    /// Display diagnostic below the line they occur.
    pub inline: InlineDiagnosticsConfig,
    pub end_of_line: EndOfLineDiagnosticsConfig,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct EndOfLineDiagnosticsConfig {
    pub severity: DiagnosticFilter,
}

impl Default for EndOfLineDiagnosticsConfig {
    fn default() -> Self {
        Self {
            severity: DiagnosticFilter::Enable(Severity::Hint),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct IndentConfig {
    /// Enables smart tab
    pub smart_tab: Option<SmartTabConfig>,
    /// Which indent heuristic to use when a new line is inserted
    #[serde(default)]
    pub heuristic: IndentationHeuristic,
}

impl Default for IndentConfig {
    fn default() -> Self {
        Self {
            smart_tab: Some(SmartTabConfig::default()),
            heuristic: IndentationHeuristic::default(),
        }
    }
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BufferLineConfig {
    /// Persistently display open buffers along the top
    pub show: BufferLine,
    pub separator: String,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct RainbowBracketsConfig {
    /// Whether to render rainbow colors for matching brackets. Defaults to `false`.
    pub enable: bool,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct PathCompletionConfig {
    /// Enable filepath completion.
    /// Show files and directories if an existing path at the cursor was recognized,
    /// either absolute or relative to the current opened document or current working directory (if the buffer is not yet saved).
    /// Defaults to true.
    pub enable: bool,
}

impl Default for PathCompletionConfig {
    fn default() -> Self {
        Self { enable: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T>(config: &T) -> String
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let serialized = toml::to_string(config).unwrap();
        assert_eq!(&toml::from_str::<T>(&serialized).unwrap(), config);
        serialized
    }

    #[test]
    fn gutter_shapes_preserve_case_insensitive_names_and_reject_unknown_fields() {
        let short: Config = toml::from_str("gutters = ['DIFF', 'line-numbers']").unwrap();
        let detailed: Config =
            toml::from_str("[gutters]\nlayout = ['diff', 'line-numbers']").unwrap();
        assert_eq!(short.gutters, detailed.gutters);
        round_trip(&detailed);
        for source in [
            "gutters = ['unknown']",
            "[gutters]\nunknown = true",
            "gutters = 1",
        ] {
            assert!(toml::from_str::<Config>(source).is_err(), "{source}");
        }
    }

    #[test]
    fn popup_border_overrides_inherit_round_trip_and_validate() {
        let config: Config = toml::from_str(
            r#"
            border-style = 'double'
            [lsp.hover]
            border-style = 'none'
            [completion]
            border-style = 'inherit'
        "#,
        )
        .unwrap();
        assert_eq!(
            config.lsp.hover.border_style.resolve(config.border_style),
            BorderStyle::None
        );
        assert_eq!(
            config.completion.border_style.resolve(config.border_style),
            BorderStyle::Double
        );
        round_trip(&config);
        assert!(toml::from_str::<Config>("[completion]\nborder-style = 'invalid'").is_err());
    }

    #[test]
    fn presentation_settings_round_trip_overrides() {
        let config: Config = toml::from_str(
            r#"
            border-style = 'quadrant-inside'
            [command-line]
            show = 'auto'
            [splits]
            strategy = 'balanced'
            [picker]
            layout = 'centered'
            show-keybindings = false
        "#,
        )
        .unwrap();
        assert_eq!(config.border_style, BorderStyle::QuadrantInside);
        assert_eq!(config.command_line.show, CommandLineShow::Auto);
        assert_eq!(config.splits.strategy, SplitStrategy::Balanced);
        assert_eq!(config.picker.layout, PickerLayout::Centered);
        assert!(!config.picker.show_keybindings);
        round_trip(&config);
        assert!(toml::from_str::<Config>("[picker]\nwidth = 90").is_err());
    }

    #[test]
    fn rulers_round_trip_single_column_characters() {
        for character in ['┊', '│', '|', ' '] {
            let config: RulersConfig = toml::from_str(&format!(
                "columns = [80, 120]\nstyle = 'glyph'\ncharacter = '{character}'"
            ))
            .unwrap();
            assert_eq!(config.character, character);
            assert_eq!(config.columns, [80, 120]);
            assert_eq!(config.style, RulerStyle::Glyph);
            round_trip(&config);
        }
    }

    #[test]
    fn rulers_reject_invalid_characters_and_unknown_fields() {
        for source in [
            "character = ''",
            "character = 'ab'",
            "character = '界'",
            "character = '\u{0301}'",
            "character = '\u{200b}'",
            r#"character = "\n""#,
            "character = 1",
            "char = '|'",
            "style = 'line'",
            "style = 1",
        ] {
            assert!(toml::from_str::<RulersConfig>(source).is_err(), "{source}");
        }
    }

    #[test]
    fn cursor_shapes_default_each_omitted_mode() {
        let shapes: CursorShapeConfig = toml::from_str("insert = 'bar'").unwrap();
        assert_eq!(shapes.normal, CursorKind::Block);
        assert_eq!(shapes.select, CursorKind::Block);
        assert_eq!(shapes.insert, CursorKind::Bar);
        round_trip(&shapes);
        assert!(toml::from_str::<CursorShapeConfig>("unknown = 'bar'").is_err());
    }

    #[test]
    fn cursor_rendering_and_color_are_opt_in_and_round_trip() {
        assert_eq!(
            CursorConfig::default().native_color,
            NativeCursorColor::Terminal
        );
        assert!(toml::from_str::<CursorConfig>("native-color = 'invalid'").is_err());
        assert_eq!(
            CursorConfig::default().block_rendering,
            BlockCursorRendering::Software
        );
        assert_eq!(
            toml::from_str::<CursorConfig>("").unwrap().block_rendering,
            BlockCursorRendering::Software
        );
        let config: CursorConfig = toml::from_str(
            "block-rendering = 'native'\nnative-color = 'theme'\n[shape]\ninsert = 'bar'",
        )
        .unwrap();
        assert_eq!(config.block_rendering, BlockCursorRendering::Native);
        assert_eq!(config.native_color, NativeCursorColor::Theme);
        assert_eq!(config.shape.normal, CursorKind::Block);
        assert_eq!(config.shape.insert, CursorKind::Bar);
        round_trip(&config);
        for value in ["'invalid'", "true", "42"] {
            assert!(toml::from_str::<CursorConfig>(&format!("block-rendering = {value}")).is_err());
        }
    }

    #[test]
    fn watcher_and_diagnostic_settings_keep_their_file_format() {
        let config: Config = toml::from_str(
            "[files.watch]\nmax-depth = 3\n[diagnostics.inline]\ncursor-line = 'error'",
        )
        .unwrap();
        assert_eq!(config.files.watch.max_depth, Some(3));
        assert!(config.files.watch.enable);
        assert_eq!(
            config.diagnostics.inline.cursor_line,
            DiagnosticFilter::Enable(Severity::Error)
        );
        assert_eq!(
            config.diagnostics.inline.other_lines,
            DiagnosticFilter::Disable
        );
    }

    #[test]
    fn search_limit_and_statusline_configuration_round_trip() {
        for (source, limit) in [
            ("max-matches = 42", Some(42)),
            ("max-matches = 'none'", None),
            ("max-matches = 0", Some(0)),
            ("", Some(100)),
        ] {
            let config: Config = toml::from_str(&format!(
                "[search]\n{source}\n[statusline]\nright = ['search-position', 'position']"
            ))
            .unwrap();
            assert_eq!(config.search.match_limit(), limit);
            assert!(config.statusline.shows_search_position());
            round_trip(&config);
        }
        for value in ["-1", "'unlimited'", "true", "1.5"] {
            assert!(toml::from_str::<Config>(&format!("[search]\nmax-matches = {value}")).is_err());
        }
        assert!(Config::default().statusline.shows_search_position());
    }
}
