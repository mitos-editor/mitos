use super::*;

type QuicklistCallback<T> = Box<dyn Fn(&Editor, &T) -> Option<QuicklistEntry>>;
type QuicklistBatchCallback<T> = Box<dyn Fn(&mut Context, Vec<&T>, event::TaskHandle)>;

pub(super) enum QuicklistExport<T> {
    File,
    Item(QuicklistCallback<T>),
    Batch {
        export: QuicklistBatchCallback<T>,
        task: event::TaskController,
    },
}

impl<T> QuicklistExport<T> {
    pub(super) fn cancel(&mut self) {
        if let Self::Batch { task, .. } = self {
            task.cancel();
        }
    }
}

impl<T: Send + Sync + 'static, D: Send + Sync + 'static> Picker<T, D> {
    /// Defines how the contents of the picker are transformed into quicklist entries.
    pub fn with_quicklist(
        mut self,
        quicklist_fn: impl Fn(&Editor, &T) -> Option<QuicklistEntry> + 'static,
    ) -> Self {
        self.quicklist = QuicklistExport::Item(Box::new(quicklist_fn));
        self
    }

    /// Resolve a snapshot of matched items when the user explicitly exports them.
    pub(crate) fn with_quicklist_batch(
        mut self,
        callback: impl Fn(&mut Context, Vec<&T>, event::TaskHandle) + 'static,
    ) -> Self {
        self.quicklist = QuicklistExport::Batch {
            export: Box::new(callback),
            task: event::TaskController::new(),
        };
        self
    }

    pub(super) fn populate_quicklist(&mut self, ctx: &mut Context) {
        let snapshot = self.results.matcher.snapshot();
        let items = snapshot.matched_items(..).map(|item| item.data);
        let entries: Vec<_> = match (&mut self.quicklist, &self.file_fn) {
            (QuicklistExport::Batch { export, task }, _) => {
                export(ctx, items.collect(), task.restart());
                return;
            }
            (QuicklistExport::Item(entry), _) => {
                items.filter_map(|item| entry(ctx.editor, item)).collect()
            }
            (QuicklistExport::File, None) => Vec::new(),
            (QuicklistExport::File, Some(file)) => items
                .filter_map(|item| {
                    let (location, lines) = file(ctx.editor, item)?;
                    let target = match location {
                        PathOrId::Path(path) => QuicklistTarget::Path(path.to_path_buf()),
                        PathOrId::Id(id) => QuicklistTarget::Document(id),
                    };
                    let position = lines.map_or(QuicklistPosition::None, |(start, end)| {
                        QuicklistPosition::LineRange { start, end }
                    });
                    Some(QuicklistEntry { target, position })
                })
                .collect(),
        };
        let count = entries.len();
        ctx.editor.replace_quicklist(entries);
        if count == 0 {
            ctx.editor
                .set_status("No quicklist entries available for this picker");
        } else {
            ctx.editor
                .set_status(format!("Quicklist populated with {count} entries"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{test::*, *};
    use crate::config::Config;

    #[tokio::test]
    async fn quicklist_export_keeps_file_locations_with_a_custom_preview() -> anyhow::Result<()> {
        struct Preview;
        impl PickerPreview<&'static str> for Preview {
            fn render(
                &mut self,
                _: Option<&&'static str>,
                _: Rect,
                _: &mut Surface,
                _: &mut DrawContext,
            ) {
            }
            fn cancel(&mut self) {}
        }

        let mut app = application(false)?;
        let mut picker = Picker::new(
            app.editor.redraw().clone(),
            [Column::new("file", |item: &&str, _| {
                (*item).to_owned().into()
            })],
            0,
            ["notes.txt"],
            (),
            |_, _, _| {},
        )
        .with_preview(|_, item| Some((std::path::Path::new(*item).into(), Some((2, 4)))))
        .with_custom_preview(Preview);
        until(&mut picker, &mut app, |picker| picker.selection().is_some()).await?;
        event_with_config(
            &mut picker,
            &mut app,
            &Config::default(),
            Event::Key("C-q".parse()?),
        );
        assert_eq!(
            app.editor.quicklist.entries(),
            &[QuicklistEntry {
                target: QuicklistTarget::Path("notes.txt".into()),
                position: QuicklistPosition::LineRange { start: 2, end: 4 },
            }]
        );
        Ok(())
    }

    #[tokio::test]
    async fn closing_the_picker_cancels_batch_export() -> anyhow::Result<()> {
        use std::{cell::RefCell, rc::Rc};

        let mut app = application(false)?;
        let pending = Rc::new(RefCell::new(None));
        let capture = pending.clone();
        let mut picker = Picker::new(
            app.editor.redraw().clone(),
            [Column::new("row", |item: &u8, _| item.to_string().into())],
            0,
            [1],
            (),
            |_, _, _| {},
        )
        .with_quicklist_batch(move |_, items, task| {
            assert_eq!(items, [&1]);
            *capture.borrow_mut() = Some(task);
        });
        until(&mut picker, &mut app, |picker| picker.selection().is_some()).await?;
        let config = Config::default();
        event_with_config(&mut picker, &mut app, &config, Event::Key("C-q".parse()?));
        let task = pending.take().expect("export started");
        assert!(!task.is_canceled());
        event_with_config(&mut picker, &mut app, &config, Event::Key("esc".parse()?));
        assert!(task.is_canceled());
        Ok(())
    }
}
