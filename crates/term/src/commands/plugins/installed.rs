//! Browse installed packages without running their setup functions.

use std::path::Path;

use plugins::InstalledComponent;
use tui::{buffer::Buffer, text::Line};
use view::{graphics::Rect, Editor};

use crate::{
    compositor::{Context, DrawContext, EventResult},
    job::Callback,
    keymap::component::{action_hint, PickerAction},
    ui::{
        overlay::overlaid,
        picker::{scroll::PreviewScroll, PickerPreview, PreviewAction},
        Picker, PickerColumn,
    },
};

use super::{plugin_dir, reload_installed};

struct Entry {
    id: String,
    version: String,
    source: String,
    component: anyhow::Result<Option<InstalledComponent>>,
    receipt_error: Option<String>,
}

impl Entry {
    fn read(root: &Path, id: String) -> Self {
        let (version, source, receipt_error) = match plugins::installed_release(root, &id) {
            Ok(Some(release)) => (
                release.tag.replace(char::is_control, " "),
                release.repository.replace(char::is_control, " "),
                None,
            ),
            Ok(None) => ("—".into(), "Unknown source".into(), None),
            Err(error) => (
                "—".into(),
                "Invalid receipt".into(),
                Some(format!("{error:#}")),
            ),
        };
        Self {
            component: InstalledComponent::find(root, &id),
            id,
            version,
            source,
            receipt_error,
        }
    }

    fn details(&self, editor: &Editor) -> Vec<Line<'_>> {
        let mut lines = vec![
            Line::styled(self.id.as_str(), editor.theme.get("ui.text.focus")),
            Line::raw(format!("{}  {}", self.source, self.version)),
            Line::default(),
        ];
        let details = editor.plugin_details(&self.id);
        let loaded = !details.commands.is_empty()
            || !details.hooks.is_empty()
            || !details.providers.is_empty();
        let mut show_error = |title: &'static str, message: &str| {
            lines.push(Line::styled(title, editor.theme.get("error")));
            lines.push(Line::raw(message.replace(char::is_control, " ")));
            lines.push(Line::default());
        };
        if let Some(message) = &self.receipt_error {
            show_error("Cannot read install details", message);
        }
        match &self.component {
            Err(error) => show_error("Load error", &format!("{error:#}")),
            Ok(None) => lines.push(Line::raw("Assets only. Restart Mitos to apply changes.")),
            Ok(Some(_)) => {
                if let Some(error) = details.load_error {
                    show_error("Load error", error);
                } else if editor.plugin_is_starting(&self.id) {
                    lines.push(Line::raw("Loading"));
                } else if !loaded {
                    lines.push(Line::raw("Not loaded"));
                }
            }
        }
        if loaded {
            lines.push(Line::styled(
                "Active features",
                editor.theme.get("ui.text.focus"),
            ));
            for provider in details.providers {
                lines.push(Line::raw(provider.to_string()));
            }
            for (name, description) in details.commands {
                lines.push(Line::raw(format!(
                    ":{name}  {}",
                    description.replace(char::is_control, " ")
                )));
            }
            for name in details.hooks {
                lines.push(Line::raw(format!("Hook {name}")));
            }
        }
        lines
    }
}

pub(in crate::commands) fn browse(cx: &mut Context, _: command_line::Args) -> anyhow::Result<()> {
    let root = plugin_dir();
    cx.jobs.callback(async move {
        let entries = tokio::task::spawn_blocking(move || {
            plugins::installed_names(&root).map(|ids| {
                ids.into_iter()
                    .map(|id| Entry::read(&root, id))
                    .collect::<Vec<_>>()
            })
        })
        .await??;
        Ok(Callback::ui(move |compositor, cx| {
            if entries.is_empty() {
                cx.editor.set_status("No plugins installed");
                return;
            }
            let picker = Picker::new(
                cx.editor.redraw().clone(),
                [
                    PickerColumn::new("plugin", |entry: &Entry, _| entry.id.as_str().into()),
                    PickerColumn::new("version", |entry: &Entry, _| entry.version.as_str().into()),
                    PickerColumn::new("source", |entry: &Entry, _| entry.source.as_str().into()),
                ],
                0,
                entries,
                (),
                |cx, entry, _| {
                    if let Err(error) = reload_installed(cx, Some(entry.id.clone())) {
                        cx.editor.set_error(|| error.to_string());
                    }
                },
            )
            .with_title("Installed plugins")
            .with_help(|keys| {
                vec![format!(
                    "{} reload",
                    action_hint(&keys.picker, &PickerAction::Accept)
                )]
            })
            .with_custom_preview(Details::default())
            .truncate_start(false);
            compositor.push(Box::new(overlaid(picker)));
        }))
    });
    Ok(())
}

#[derive(Default)]
struct Details {
    selected: String,
    scroll: PreviewScroll,
}

impl PickerPreview<Entry> for Details {
    fn cancel(&mut self) {
        *self = Self::default();
    }

    fn render(
        &mut self,
        item: Option<&Entry>,
        area: Rect,
        surface: &mut Buffer,
        cx: &mut DrawContext,
    ) {
        let Some(entry) = item else { return };
        if self.selected != entry.id {
            self.selected.clone_from(&entry.id);
            self.scroll.offset = 0;
        }
        self.scroll.render_text(
            entry.details(cx.editor).into(),
            area,
            surface,
            &cx.editor.theme,
        );
    }

    fn action(&mut self, _: Option<&Entry>, action: PreviewAction, _: &mut Context) -> EventResult {
        match action {
            PreviewAction::ScrollDown => self.scroll.scroll(true),
            PreviewAction::ScrollUp => self.scroll.scroll(false),
            _ => (),
        }
        EventResult::Consumed(None)
    }
}
