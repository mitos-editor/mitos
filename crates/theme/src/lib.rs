//! Theme parsing, palette resolution, and style lookup without editor or protocol state.

pub mod icons;
pub mod scopes;

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, RwLock},
};

use anyhow::Result;
use editor_core::{hashmap, highlight::Highlight};
use loader::theme::Resources;
pub use loader::theme::{BASE16_DEFAULT_THEME_DATA, DEFAULT_THEME_DATA};
use log::warn;
use serde::{Deserialize, Deserializer};
use toml::{map::Map, Value};

use ui_core::graphics::{ColorExt as _, StyleExt as _, UnderlineStyle};
pub use ui_core::{
    graphics::{Color, Modifier, Style},
    theme::Mode,
};

pub static DEFAULT_THEME: LazyLock<Theme> = LazyLock::new(|| Theme {
    name: "default".into(),
    ..Theme::from(DEFAULT_THEME_DATA.clone())
});

pub static BASE16_DEFAULT_THEME: LazyLock<Theme> = LazyLock::new(|| Theme {
    name: "base16_default".into(),
    ..Theme::from(BASE16_DEFAULT_THEME_DATA.clone())
});

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all = "kebab-case")]
pub enum Config {
    Constant(String),
    Adaptive {
        light: String,
        dark: String,
        /// A theme to choose when the terminal did not declare either light or dark mode.
        /// When not specified the dark theme is preferred.
        fallback: Option<String>,
    },
}

impl Default for Config {
    fn default() -> Self {
        Self::Adaptive {
            light: "modus_operandi".into(),
            dark: "modus_vivendi".into(),
            fallback: None,
        }
    }
}

impl Config {
    pub fn choose(&self, preference: Option<Mode>) -> &str {
        match self {
            Config::Constant(theme) => theme,
            Config::Adaptive {
                light,
                dark,
                fallback,
            } => match preference {
                Some(Mode::Light) => light,
                Some(Mode::Dark) => dark,
                None => fallback.as_ref().unwrap_or(dark),
            },
        }
    }

    pub fn is_adaptive(&self) -> bool {
        matches!(self, Self::Adaptive { .. })
    }
}

#[derive(Clone, Debug)]
pub struct Loader {
    resources: Resources,
}
impl Loader {
    /// Interpret themes loaded from an explicit set of resource paths.
    pub fn new(resources: Resources) -> Self {
        Self { resources }
    }

    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    /// Loads a theme searching directories in priority order.
    pub fn load(&self, name: &str) -> Result<Theme> {
        let (theme, warnings) = self.load_with_warnings(name)?;

        for warning in warnings {
            warn!("Theme '{}': {}", name, warning);
        }

        Ok(theme)
    }

    /// Loads a theme searching directories in priority order, returning any warnings
    pub fn load_with_warnings(&self, name: &str) -> Result<(Theme, Vec<String>)> {
        if name == "default" {
            return Ok((self.default_theme(), Vec::new()));
        }
        if name == "base16_default" {
            return Ok((self.base16_default(), Vec::new()));
        }

        // An empty ui.background replaces the entire style. Keep the nearest
        // ancestor's color for blending without painting the editor background.
        let mut inherited_background = None;
        let source = self.resources.load_with_parents(name, |parent| {
            if let Some(bg) = parent
                .get("ui.background")
                .and_then(|style| style.get("bg"))
            {
                inherited_background = Some(bg.clone());
            }
        })?;
        let (theme, warnings) = Theme::from_toml(source, inherited_background);

        let theme = Theme {
            name: name.into(),
            ..theme
        };
        Ok((theme, warnings))
    }

    pub fn default_theme(&self) -> Theme {
        DEFAULT_THEME.clone()
    }

    /// Returns the alternative 16-color default theme
    pub fn base16_default(&self) -> Theme {
        BASE16_DEFAULT_THEME.clone()
    }
}

#[derive(Debug, Clone)]
struct ThemeRevision(u64);
impl Default for ThemeRevision {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Theme {
    revision: ThemeRevision,
    name: String,
    inherited_background: Option<Color>,

    // UI styles are stored in a HashMap
    styles: HashMap<String, Style>,
    // tree-sitter highlight styles are stored in a Vec to optimize lookups
    scopes: Vec<String>,
    highlights: Vec<Style>,
    /// Reverse map from scope string to its `Highlight` index. `find_highlight_exact`
    /// is called many times per frame, so we optimize lookups.
    scope_index: HashMap<String, Highlight>,
    rainbow_length: usize,
    syntax_cache: Arc<RwLock<HashMap<String, Option<Style>>>>,
}

impl From<Value> for Theme {
    fn from(value: Value) -> Self {
        let (theme, warnings) = Theme::from_toml(value, None);
        for warning in warnings {
            warn!("{}", warning);
        }
        theme
    }
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let values = Map::<String, Value>::deserialize(deserializer)?;
        let (theme, warnings) = Theme::from_keys(values, None);
        for warning in warnings {
            warn!("{}", warning);
        }
        Ok(theme)
    }
}

fn default_symbol_highlight(styles: &HashMap<String, Style>) -> Style {
    let background = styles.get("ui.background").and_then(|style| style.bg);
    let selection = styles
        .get("ui.selection.primary")
        .and_then(|style| style.bg)
        .or_else(|| styles.get("ui.selection").and_then(|style| style.bg));

    if let (Some(Color::Rgb(r, g, b)), Some(Color::Rgb(sr, sg, sb))) = (background, selection) {
        // A weaker version of the theme's selection preserves its palette and
        // source foregrounds while keeping both kinds of selection distinct.
        let mix = |base: u8, selected: u8| ((u16::from(base) + u16::from(selected)) / 2) as u8;
        let tint = Color::Rgb(mix(r, sr), mix(g, sg), mix(b, sb));
        if Some(tint) != background
            && ["ui.selection", "ui.selection.primary"]
                .iter()
                .all(|scope| styles.get(*scope).and_then(|style| style.bg) != Some(tint))
        {
            return Style::default().bg(tint);
        }
    }

    // Terminal palette colors and transparent backgrounds cannot be blended
    // reliably. Weight is portable and does not obscure selections.
    Style::default().add_modifier(Modifier::BOLD)
}

/// Resolve syntax selectors from broad to specific, merging individual style
/// properties. A wildcard supplies cross-kind traits; kind-specific rules win.
fn resolve_syntax(styles: &HashMap<String, Style>, scope: &str) -> Option<Style> {
    let classification = scopes::Classification::parse(scope)?;
    let mut matches: Vec<_> = styles
        .iter()
        .filter_map(|(selector, style)| {
            scopes::specificity_for(selector, &classification)
                .map(|specificity| (specificity, selector.as_str(), *style))
        })
        .collect();
    matches.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let mut result: Option<Style> = None;
    for (_, _, style) in matches {
        result = Some(result.unwrap_or_default().patch(style));
    }
    result
}

fn default_rainbow() -> Vec<Style> {
    vec![
        Style::default().fg(Color::Red),
        Style::default().fg(Color::Yellow),
        Style::default().fg(Color::Green),
        Style::default().fg(Color::Blue),
        Style::default().fg(Color::Cyan),
        Style::default().fg(Color::Magenta),
    ]
}
impl Theme {
    /// Identity of immutable resolved styles. Clones retain the same revision.
    pub fn revision(&self) -> u64 {
        self.revision.0
    }

    /// To allow `Highlight` to represent arbitrary RGB colors without turning it into an enum,
    /// we interpret the last 256^3 numbers as RGB.
    const RGB_START: u32 = (u32::MAX << (8 + 8 + 8)) - 1 - (u32::MAX - Highlight::MAX);

    /// Interpret a Highlight with the RGB foreground
    fn decode_rgb_highlight(highlight: Highlight) -> Option<(u8, u8, u8)> {
        (highlight.get() > Self::RGB_START).then(|| {
            let [b, g, r, ..] = (highlight.get() + 1).to_le_bytes();
            (r, g, b)
        })
    }

    /// Create a Highlight that represents an RGB color
    pub fn rgb_highlight(r: u8, g: u8, b: u8) -> Highlight {
        // -1 because highlight is "non-max": u32::MAX is reserved for the null pointer
        // optimization.
        Highlight::new(u32::from_le_bytes([b, g, r, u8::MAX]) - 1)
    }

    #[inline]
    pub fn highlight(&self, highlight: Highlight) -> Style {
        if let Some((red, green, blue)) = Self::decode_rgb_highlight(highlight) {
            Style::new().fg(Color::Rgb(red, green, blue))
        } else {
            self.highlights[highlight.idx()]
        }
    }

    #[inline]
    pub fn scope(&self, highlight: Highlight) -> &str {
        &self.scopes[highlight.idx()]
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn get(&self, scope: &str) -> Style {
        self.try_get(scope).unwrap_or_default()
    }

    /// Mix one part foreground into seven parts of the editor background.
    /// Transparent themes can blend against an inherited RGB background.
    /// Missing or terminal-palette colors return `None`; callers choose a fallback.
    pub fn tinted_background(&self, foreground: Option<Color>) -> Option<Color> {
        let background = self.get("ui.background").bg.or(self.inherited_background);
        match (background, foreground) {
            (Some(Color::Rgb(r, g, b)), Some(Color::Rgb(fr, fg, fb))) => {
                let mix = |base: u8, tint: u8| ((u16::from(base) * 7 + u16::from(tint)) / 8) as u8;
                Some(Color::Rgb(mix(r, fr), mix(g, fg), mix(b, fb)))
            }
            _ => None,
        }
    }

    /// Resolve syntax selectors by composing their properties. Interface and
    /// custom scopes use longest-prefix fallback: `ui.text.focus` tries
    /// `ui.text` and then `ui` when no exact style is available.
    pub fn try_get(&self, scope: &str) -> Option<Style> {
        if let Some(id) = self.find_highlight_exact(scope) {
            return Some(self.highlight(id));
        }
        if scopes::Classification::parse(scope).is_some() {
            let cached = self.syntax_cache.read().unwrap().get(scope).copied();
            if let Some(style) = cached {
                return style;
            }
            let style = resolve_syntax(&self.styles, scope);
            self.syntax_cache
                .write()
                .unwrap()
                .insert(scope.to_owned(), style);
            return style;
        }
        scope_prefixes(scope).find_map(|s| self.styles.get(s).copied())
    }

    /// Get the style of a scope, without falling back to dot separated broader
    /// scopes. For example if `ui.text.focus` is not defined in the theme, it
    /// will return `None`, even if `ui.text` is.
    pub fn try_get_exact(&self, scope: &str) -> Option<Style> {
        self.styles.get(scope).copied()
    }

    #[inline]
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    pub fn find_highlight_exact(&self, scope: &str) -> Option<Highlight> {
        self.scope_index.get(scope).copied()
    }

    pub fn find_highlight(&self, scope: &str) -> Option<Highlight> {
        scope_prefixes(scope).find_map(|scope| self.find_highlight_exact(scope))
    }

    /// Explicit selectors contributing to a syntax classification, in application order.
    pub fn matching_selectors<'a>(&'a self, scope: &str) -> Vec<&'a str> {
        let Some(classification) = scopes::Classification::parse(scope) else {
            return Vec::new();
        };
        let mut selectors: Vec<_> = self
            .styles
            .keys()
            .filter_map(|selector| {
                scopes::specificity_for(selector, &classification)
                    .map(|rank| (rank, selector.as_str()))
            })
            .collect();
        selectors.sort_unstable();
        selectors.into_iter().map(|(_, name)| name).collect()
    }

    pub fn is_16_color(&self) -> bool {
        self.styles.iter().all(|(_, style)| {
            [style.fg, style.bg]
                .into_iter()
                .all(|color| !matches!(color, Some(Color::Rgb(..))))
        })
    }

    pub fn rainbow_length(&self) -> usize {
        self.rainbow_length
    }

    fn from_toml(value: Value, inherited_background: Option<Value>) -> (Self, Vec<String>) {
        if let Value::Table(table) = value {
            Theme::from_keys(table, inherited_background)
        } else {
            warn!("Expected theme TOML value to be a table, found {:?}", value);
            Default::default()
        }
    }

    fn from_keys(
        mut values: Map<String, Value>,
        inherited_background: Option<Value>,
    ) -> (Self, Vec<String>) {
        let mut styles = HashMap::new();
        let mut scopes = Vec::new();
        let mut highlights = Vec::new();
        let mut rainbow_length = 0;

        let mut warnings = Vec::new();

        // TODO: alert user of parsing failures in editor
        let palette = values
            .remove("palette")
            .map(|value| {
                ThemePalette::try_from(value).unwrap_or_else(|err| {
                    warnings.push(err);
                    ThemePalette::default()
                })
            })
            .unwrap_or_default();
        // remove inherits from value to prevent errors
        let _ = values.remove("inherits");
        styles.reserve(values.len());
        scopes.reserve(values.len());
        highlights.reserve(values.len());

        for (i, style) in values
            .remove("rainbow")
            .and_then(|value| match palette.parse_style_array(value) {
                Ok(styles) => Some(styles),
                Err(err) => {
                    warnings.push(err);
                    None
                }
            })
            .unwrap_or_else(default_rainbow)
            .into_iter()
            .enumerate()
        {
            let name = format!("rainbow.{i}");
            styles.insert(name.clone(), style);
            scopes.push(name);
            highlights.push(style);
            rainbow_length += 1;
        }

        for (name, style_value) in values {
            let mut style = Style::default();
            if let Err(err) = palette.parse_style(&mut style, style_value) {
                warnings.push(format!("Failed to parse style for key {name:?}. {err}"));
            }

            // these are used both as UI and as highlights
            styles.insert(name.clone(), style);
            scopes.push(name);
            highlights.push(style);
        }

        // Reference highlights must remain distinct from selections, including in
        // custom themes that do not define a dedicated style.
        if !styles.contains_key("ui.highlight.symbol") {
            let style = default_symbol_highlight(&styles);
            styles.insert("ui.highlight.symbol".into(), style);
            scopes.push("ui.highlight.symbol".into());
            highlights.push(style);
        }

        for scope in ["diff.plus.word", "diff.minus.word"] {
            if !styles.contains_key(scope) {
                let style = Style::default().add_modifier(Modifier::BOLD);
                styles.insert(scope.into(), style);
                scopes.push(scope.into());
                highlights.push(style);
            }
        }

        // Compile composed syntax styles once, keeping the render loop an indexed
        // lookup. The inventory is generated from bundled queries; custom theme keys
        // are retained and custom scopes still support ordinary prefix fallback.
        let candidates: std::collections::BTreeSet<_> = scopes
            .iter()
            .cloned()
            .chain(crate::scopes::CAPTURES.iter().map(|s| s.to_string()))
            .chain(crate::scopes::KINDS.iter().map(|(s, _)| s.to_string()))
            .collect();
        for name in candidates {
            if crate::scopes::Classification::parse(&name).is_some() {
                let style = resolve_syntax(&styles, &name).unwrap_or_default();
                if let Some(index) = scopes.iter().position(|s| s == &name) {
                    highlights[index] = style;
                } else {
                    scopes.push(name);
                    highlights.push(style);
                }
            }
        }

        let scope_index = scopes
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), Highlight::new(i as u32)))
            .collect();

        let theme = Self {
            inherited_background: inherited_background.and_then(|bg| palette.parse_color(bg).ok()),
            styles,
            scopes,
            highlights,
            scope_index,
            rainbow_length,
            ..Default::default()
        };
        (theme, warnings)
    }
}

fn scope_prefixes(scope: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(scope), |scope| Some(scope.rsplit_once('.')?.0))
}

struct ThemePalette {
    palette: HashMap<String, Color>,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            palette: hashmap! {
                "default".to_string() => Color::Reset,
                "black".to_string() => Color::Black,
                "red".to_string() => Color::Red,
                "green".to_string() => Color::Green,
                "yellow".to_string() => Color::Yellow,
                "blue".to_string() => Color::Blue,
                "magenta".to_string() => Color::Magenta,
                "cyan".to_string() => Color::Cyan,
                "gray".to_string() => Color::DarkGray,
                "light-red".to_string() => Color::LightRed,
                "light-green".to_string() => Color::LightGreen,
                "light-yellow".to_string() => Color::LightYellow,
                "light-blue".to_string() => Color::LightBlue,
                "light-magenta".to_string() => Color::LightMagenta,
                "light-cyan".to_string() => Color::LightCyan,
                "light-gray".to_string() => Color::Gray,
                "white".to_string() => Color::White,
            },
        }
    }
}

impl ThemePalette {
    pub fn new(palette: HashMap<String, Color>) -> Self {
        let ThemePalette {
            palette: mut default,
        } = ThemePalette::default();

        default.extend(palette);
        Self { palette: default }
    }

    pub fn string_to_rgb(s: &str) -> Result<Color, String> {
        if s.starts_with('#') {
            Color::from_hex(s).map_err(|e| format!("{e}: {s}"))
        } else {
            Self::ansi_string_to_rgb(s)
        }
    }

    fn ansi_string_to_rgb(s: &str) -> Result<Color, String> {
        if let Ok(index) = s.parse::<u8>() {
            return Ok(Color::Indexed(index));
        }
        Err(format!("Malformed ANSI: {}", s))
    }

    fn parse_value_as_str(value: &Value) -> Result<&str, String> {
        value
            .as_str()
            .ok_or(format!("Unrecognized value: {}", value))
    }

    pub fn parse_color(&self, value: Value) -> Result<Color, String> {
        let value = Self::parse_value_as_str(&value)?;

        self.palette
            .get(value)
            .copied()
            .map_or_else(|| Self::string_to_rgb(value), Ok)
    }

    pub fn parse_modifier(value: &Value) -> Result<Modifier, String> {
        let modifier = match value.as_str() {
            Some("bold") => Modifier::BOLD,
            Some("dim") => Modifier::DIM,
            Some("italic") => Modifier::ITALIC,
            Some("slow_blink") => Modifier::SLOW_BLINK,
            Some("rapid_blink") => Modifier::RAPID_BLINK,
            Some("reversed") => Modifier::REVERSED,
            Some("hidden") => Modifier::HIDDEN,
            Some("crossed_out") => Modifier::CROSSED_OUT,
            _ => return Err(format!("Invalid modifier: {}", value)),
        };
        Ok(modifier)
    }

    pub fn parse_underline_style(value: &Value) -> Result<UnderlineStyle, String> {
        if value.as_str() == Some("none") {
            return Ok(UnderlineStyle::Reset);
        }
        value
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or(format!("Invalid underline style: {}", value))
    }

    pub fn parse_style(&self, style: &mut Style, value: Value) -> Result<(), String> {
        if let Value::Table(entries) = value {
            for (name, mut value) in entries {
                match name.as_str() {
                    "fg" => *style = style.fg(self.parse_color(value)?),
                    "bg" => *style = style.bg(self.parse_color(value)?),
                    "underline" => {
                        let table = value.as_table_mut().ok_or("Underline must be table")?;
                        if let Some(value) = table.remove("color") {
                            *style = style.underline_color(self.parse_color(value)?);
                        }
                        if let Some(value) = table.remove("style") {
                            *style = style.underline_style(Self::parse_underline_style(&value)?);
                        }

                        if let Some(attr) = table.keys().next() {
                            return Err(format!("Invalid underline attribute: {attr}"));
                        }
                    }
                    "modifiers" => {
                        let modifiers = value.as_array().ok_or("Modifiers should be an array")?;

                        for modifier in modifiers {
                            if modifier.as_str() == Some("underlined") {
                                *style = style.underline_style(UnderlineStyle::Line);
                            } else {
                                *style = style.add_modifier(Self::parse_modifier(modifier)?);
                            }
                        }
                    }
                    "remove-modifiers" => {
                        let modifiers = value
                            .as_array()
                            .ok_or("Removed modifiers should be an array")?;
                        for modifier in modifiers {
                            if modifier.as_str() == Some("underlined") {
                                *style = style.underline_style(UnderlineStyle::Reset);
                            } else {
                                *style = style.remove_modifier(Self::parse_modifier(modifier)?);
                            }
                        }
                    }
                    _ => return Err(format!("Invalid style attribute: {}", name)),
                }
            }
        } else {
            *style = style.fg(self.parse_color(value)?);
        }
        Ok(())
    }

    fn parse_style_array(&self, value: Value) -> Result<Vec<Style>, String> {
        let Value::Array(values) = value else {
            return Err(format!("Could not parse value as an array: '{value}'"));
        };
        values
            .into_iter()
            .map(|value| {
                let mut style = Style::default();
                self.parse_style(&mut style, value)?;
                Ok(style)
            })
            .collect()
    }
}

impl TryFrom<Value> for ThemePalette {
    type Error = String;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        let map = match value {
            Value::Table(entries) => entries,
            _ => return Ok(Self::default()),
        };

        let mut palette = HashMap::with_capacity(map.len());
        for (name, value) in map {
            let value = Self::parse_value_as_str(&value)?;
            let color = Self::string_to_rgb(value)?;
            palette.insert(name, color);
        }

        Ok(Self::new(palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_word_styles_default_to_bold_and_preserve_empty_overrides() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "diff.plus" = "green"
            "diff.minus" = "red"
            "diff.minus.word" = {}
        }));
        let added = theme.find_highlight_exact("diff.plus.word").unwrap();
        let removed = theme.find_highlight_exact("diff.minus.word").unwrap();
        assert_eq!(
            theme.highlight(added),
            Style::default().add_modifier(Modifier::BOLD)
        );
        assert_eq!(theme.highlight(removed), Style::default());
    }

    #[test]
    fn symbol_highlights_default_to_a_weaker_selection_background() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "ui.highlight" = { bg = "blue" }
            "ui.background" = { bg = "#102030" }
            "ui.selection" = { bg = "#203040" }
            "ui.selection.primary" = { bg = "#506070" }
        }));
        let highlight = theme.find_highlight_exact("ui.highlight.symbol").unwrap();
        assert_eq!(
            theme.highlight(highlight),
            Style::default().bg(Color::Rgb(48, 64, 80))
        );
        assert_eq!(theme.get("ui.highlight").bg, Some(Color::Blue));
    }

    #[test]
    fn symbol_highlights_use_weight_when_a_distinct_tint_is_unavailable() {
        for source in [
            "",
            "\"ui.selection\" = { bg = \"blue\" }",
            "\"ui.background\" = { bg = \"black\" }\n\"ui.selection\" = { bg = \"blue\" }",
            "\"ui.background\" = { bg = \"#101010\" }\n\"ui.selection\" = { bg = \"#101010\" }",
            "\"ui.background\" = { bg = \"#101010\" }\n\"ui.selection\" = { bg = \"#111111\" }",
            "\"ui.background\" = { bg = \"#101010\" }\n\"ui.selection\" = { bg = \"#202020\" }\n\"ui.selection.primary\" = { bg = \"#303030\" }",
        ] {
            let theme = Theme::from(toml::from_str::<Value>(source).unwrap());
            assert_eq!(
                theme.get("ui.highlight.symbol"),
                Style::default().add_modifier(Modifier::BOLD),
                "{source}"
            );
        }
    }

    #[test]
    fn bundled_symbol_highlights_preserve_syntax_and_differ_from_selections() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
        let loader = Loader::new(Resources::new(vec![root]));
        for name in loader.resources().names() {
            let theme = loader.load(&name).unwrap();
            let style = theme.get("ui.highlight.symbol");
            assert_eq!(style.fg, None, "{name}: preserve syntax foregrounds");
            assert!(!style.add_modifier.contains(Modifier::UNDERLINED), "{name}");
            if let Some(bg) = style.bg {
                for scope in ["ui.background", "ui.selection", "ui.selection.primary"] {
                    assert_ne!(Some(bg), theme.get(scope).bg, "{name}: {scope}");
                }
            } else {
                assert!(style.add_modifier.contains(Modifier::BOLD), "{name}");
            }
        }
    }

    #[test]
    fn symbol_highlight_style_can_be_overridden_or_disabled() {
        for (style, expected) in [
            (
                toml::toml! { bg = "green" },
                Style::default().bg(Color::Green),
            ),
            (toml::Table::new(), Style::default()),
        ] {
            let mut values = toml::Table::new();
            values.insert("ui.highlight.symbol".into(), Value::Table(style));
            let theme = Theme::from(Value::Table(values));
            let highlight = theme.find_highlight_exact("ui.highlight.symbol").unwrap();
            assert_eq!(theme.highlight(highlight), expected);
        }
    }

    #[test]
    fn background_tint_requires_rgb_colors() {
        let theme = Theme::from(toml::Value::Table(toml::toml! {
            "ui.background" = { bg = "#101010" }
        }));
        assert_eq!(
            theme.tinted_background(Some(Color::Rgb(144, 208, 144))),
            Some(Color::Rgb(32, 40, 32))
        );
        for foreground in [
            None,
            Some(Color::Green),
            Some(Color::Indexed(42)),
            Some(Color::Reset),
        ] {
            assert_eq!(theme.tinted_background(foreground), None);
        }
        for source in ["", "\"ui.background\" = { bg = \"black\" }"] {
            let theme = Theme::from(toml::from_str::<toml::Value>(source).unwrap());
            assert_eq!(
                theme.tinted_background(Some(Color::Rgb(144, 208, 144))),
                None
            );
        }
    }

    #[test]
    fn inherited_tints_follow_the_merged_palette_and_respect_explicit_backgrounds() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(
            themes.join("parent.toml"),
            r##"
            "ui.background" = { bg = "base" }
            [palette]
            base = "#ffffff"
            "##,
        )
        .unwrap();
        std::fs::write(
            themes.join("transparent.toml"),
            r#"inherits = "parent"
            "ui.background" = {}"#,
        )
        .unwrap();
        let loader = Loader::new(Resources::new(vec![dir.path().into()]));
        for (style, expected) in [
            ("{}", Some(Color::Rgb(32, 40, 32))),
            ("{ bg = '#000000' }", Some(Color::Rgb(18, 26, 18))),
            ("{ bg = 'black' }", None),
            ("{ bg = 'default' }", None),
        ] {
            std::fs::write(
                themes.join("child.toml"),
                format!(
                    r##"
                    inherits = "transparent"
                    "ui.background" = {style}
                    [palette]
                    base = "#101010"
                    "##
                ),
            )
            .unwrap();
            let theme = loader.load("child").unwrap();
            assert_eq!(
                theme.tinted_background(Some(Color::Rgb(144, 208, 144))),
                expected,
                "{style}"
            );
        }
    }

    #[test]
    fn bundled_themes_define_link_decoration_without_a_foreground() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
        let loader = Loader::new(Resources::new(vec![root.clone()]));
        let mut names = vec!["default".to_owned(), "base16_default".to_owned()];
        for entry in std::fs::read_dir(root.join("themes")).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|extension| extension == "toml")
            {
                names.push(path.file_stem().unwrap().to_str().unwrap().to_owned());
            }
        }
        for name in names {
            let theme = loader.load(&name).unwrap();
            let highlight = theme
                .find_highlight_exact("ui.link")
                .unwrap_or_else(|| panic!("{name} must define or inherit ui.link"));
            assert_eq!(
                theme.highlight(highlight),
                Style::default().underline_style(UnderlineStyle::Line),
                "{name} must preserve syntax colors for links"
            );
        }
    }

    #[test]
    fn themes_without_link_decoration_do_not_inherit_markup_styles() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "markup.link" = "blue"
            "markup.link.url" = "red"
        }));
        assert!(theme.find_highlight_exact("ui.link").is_none());
    }

    #[test]
    fn document_link_style_can_be_overridden_or_disabled() {
        for (style, expected) in [
            (toml::toml! { fg = "red" }, Style::default().fg(Color::Red)),
            (toml::Table::new(), Style::default()),
        ] {
            let mut values = toml::Table::new();
            values.insert("ui.link".into(), Value::Table(style));
            let theme = Theme::from(Value::Table(values));
            let highlight = theme.find_highlight_exact("ui.link").unwrap();
            assert_eq!(theme.highlight(highlight), expected);
        }
    }

    #[test]
    fn syntax_traits_compose_with_kind_colors_in_any_qualifier_order() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "function" = "red"
            "function.method" = "blue"
            "*.definition" = { modifiers = ["bold"] }
            "*.deprecated" = { modifiers = ["crossed_out"] }
            "function.method.public" = { modifiers = ["italic"] }
            "function.method.definition" = { underline = { style = "line" } }
        }));
        let expected = theme.get("function.method.public.definition.deprecated");
        assert_eq!(expected.fg, Some(Color::Blue));
        assert!(expected
            .add_modifier
            .contains(Modifier::BOLD | Modifier::ITALIC | Modifier::CROSSED_OUT));
        assert_eq!(
            expected,
            theme.get("function.method.deprecated.definition.public")
        );
        let call = theme.get("function.method.public.call");
        assert_eq!(call.fg, Some(Color::Blue));
        assert!(!call.add_modifier.contains(Modifier::BOLD));
        assert_eq!(
            theme.matching_selectors("function.method.definition"),
            [
                "*.definition",
                "function",
                "function.method",
                "function.method.definition"
            ]
        );
    }

    #[test]
    fn specific_rules_can_remove_inherited_modifiers_and_underlining() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "*.definition" = { modifiers = ["bold", "italic"] }
            "function" = { fg = "green", underline = { style = "curl" } }
            "function.method.definition" = { remove-modifiers = ["bold"], underline = { style = "none" } }
        }));
        let method = theme.get("function.method.definition");
        assert_eq!(method.fg, Some(Color::Green));
        assert!(method.add_modifier.contains(Modifier::ITALIC));
        assert!(!method
            .add_modifier
            .intersects(Modifier::BOLD | Modifier::UNDERLINED));
    }

    #[test]
    fn readonly_semantic_bindings_use_explicit_theme_rules() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "variable" = "white"
            "variable.other.member" = "blue"
            "constant" = "yellow"
        }));
        assert_eq!(theme.get("variable.readonly").fg, Some(Color::White));
        assert_eq!(
            theme.get("variable.other.member.readonly").fg,
            Some(Color::Blue)
        );
        let customized = Theme::from(Value::Table(toml::toml! {
            "constant" = "yellow"
            "variable.readonly" = "red"
            "variable.other.member.readonly" = "green"
        }));
        assert_eq!(customized.get("variable.readonly").fg, Some(Color::Red));
        assert_eq!(
            customized.get("variable.other.member.readonly").fg,
            Some(Color::Green)
        );
    }

    #[test]
    fn bundled_capture_ids_preserve_classification_without_theme_specific_rules() {
        let theme = Theme::from(Value::Table(toml::toml! { "function" = "green" }));
        for scope in ["function.method.call", "function.method.definition"] {
            let id = theme.find_highlight_exact(scope).unwrap();
            assert_eq!(theme.scope(id), scope);
            assert_eq!(theme.highlight(id).fg, Some(Color::Green));
        }
        assert_eq!(theme.try_get_exact("function.method.call"), None);
        assert!(theme.find_highlight_exact("ui.selection").is_none());
    }

    #[test]
    fn syntax_composition_and_interface_prefix_lookup_remain_separate() {
        let theme = Theme::from(Value::Table(toml::toml! {
            "function" = "green"
            "function.definition" = { modifiers = ["bold"] }
            "ui.picker.match" = "red"
            "ui.picker" = { bg = "black" }
            "comment" = "gray"
            "error" = "red"
            "ui.text" = "white"
        }));
        assert_eq!(theme.get("function.definition").fg, Some(Color::Green));
        assert_eq!(theme.get("ui.picker.match").fg, Some(Color::Red));
        assert_eq!(theme.get("comment.error").fg, Some(Color::DarkGray));
        assert_eq!(theme.get("ui.text.focus").fg, Some(Color::White));
        // Custom extension scopes retain prefix fallback without being rejected.
        let custom = Theme::from(Value::Table(toml::toml! { "custom" = "blue" }));
        assert_eq!(custom.get("custom.part").fg, Some(Color::Blue));
    }

    #[test]
    fn named_grays_preserve_their_ansi_colors() {
        let theme = Theme::from(toml::Value::Table(toml::toml! {
            "ui.text" = "gray"
            "ui.text.focus" = "light-gray"
        }));
        assert_eq!(theme.get("ui.text").fg, Some(Color::DarkGray));
        assert_eq!(theme.get("ui.text.focus").fg, Some(Color::Gray));
    }

    #[test]
    fn resources_compile_inherited_styles_and_return_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(
            themes.join("parent.toml"),
            r##"
            inherits = "default"
            keyword = { fg = "accent", bg = "black", modifiers = ["bold"] }
            string = "base"
            [palette]
            accent = "#112233"
            base = "#445566"
        "##,
        )
        .unwrap();
        std::fs::write(
            themes.join("child.toml"),
            r##"
            inherits = "parent"
            keyword = { fg = "accent" }
            invalid = { nonexistent = "red" }
            [palette]
            accent = "#aabbcc"
        "##,
        )
        .unwrap();
        let loader = Loader::new(Resources::new(vec![dir.path().into()]));
        let (theme, warnings) = loader.load_with_warnings("child").unwrap();
        assert_eq!(theme.name(), "child");
        assert_eq!(
            theme.get("keyword"),
            Style::default().fg(Color::Rgb(0xaa, 0xbb, 0xcc))
        );
        assert_eq!(
            theme.get("string"),
            Style::default().fg(Color::Rgb(0x44, 0x55, 0x66))
        );
        assert_eq!(
            theme.get("ui.selection"),
            loader.default_theme().get("ui.selection")
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("nonexistent"));
        let highlight = theme.find_highlight_exact("keyword").unwrap();
        assert_eq!(theme.highlight(highlight), theme.get("keyword"));
    }

    #[test]
    fn builtin_themes_keep_names_styles_and_warning_behavior() {
        let loader = Loader::new(Resources::new(vec![]));
        for (name, expected) in [
            ("default", loader.default_theme()),
            ("base16_default", loader.base16_default()),
        ] {
            let (theme, warnings) = loader.load_with_warnings(name).unwrap();
            assert_eq!(theme.name(), name);
            assert_eq!(theme.styles, expected.styles);
            assert_eq!(theme.scopes(), expected.scopes());
            assert!(warnings.is_empty());
        }
    }

    #[test]
    fn default_theme_follows_terminal_mode() {
        let config = Config::default();
        assert!(config.is_adaptive());
        assert_eq!(config.choose(Some(Mode::Light)), "modus_operandi");
        assert_eq!(config.choose(Some(Mode::Dark)), "modus_vivendi");
        assert_eq!(config.choose(None), "modus_vivendi");
    }

    #[test]
    fn test_parse_style_string() {
        let fg = Value::String("#ffffff".to_string());

        let mut style = Style::default();
        let palette = ThemePalette::default();
        palette.parse_style(&mut style, fg).unwrap();

        assert_eq!(style, Style::default().fg(Color::Rgb(255, 255, 255)));
    }

    #[test]
    fn test_palette() {
        use editor_core::hashmap;
        let fg = Value::String("my_color".to_string());

        let mut style = Style::default();
        let palette =
            ThemePalette::new(hashmap! { "my_color".to_string() => Color::Rgb(255, 255, 255) });
        palette.parse_style(&mut style, fg).unwrap();

        assert_eq!(style, Style::default().fg(Color::Rgb(255, 255, 255)));
    }

    #[test]
    fn test_parse_style_table() {
        let table = toml::toml! {
            "keyword" = {
                fg = "#ffffff",
                bg = "#000000",
                modifiers = ["bold"],
            }
        };

        let mut style = Style::default();
        let palette = ThemePalette::default();
        for (_name, value) in table {
            palette.parse_style(&mut style, value).unwrap();
        }

        assert_eq!(
            style,
            Style::default()
                .fg(Color::Rgb(255, 255, 255))
                .bg(Color::Rgb(0, 0, 0))
                .add_modifier(Modifier::BOLD)
        );
    }

    // tests for parsing an RGB `Highlight`

    #[test]
    fn convert_to_and_from() {
        let (r, g, b) = (0xFF, 0xFE, 0xFA);
        let highlight = Theme::rgb_highlight(r, g, b);
        assert_eq!(Theme::decode_rgb_highlight(highlight), Some((r, g, b)));
    }

    /// make sure we can store all the colors at the end
    #[test]
    fn full_numeric_range() {
        assert_eq!(Highlight::MAX - Theme::RGB_START, 256_u32.pow(3));
    }

    #[test]
    fn retrieve_color() {
        // color in the middle
        let (r, g, b) = (0x14, 0xAA, 0xF7);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
        // pure black
        let (r, g, b) = (0x00, 0x00, 0x00);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
        // pure white
        let (r, g, b) = (0xff, 0xff, 0xff);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
    }
}
