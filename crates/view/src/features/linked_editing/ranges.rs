//! Validate server-linked names and compose their text edits.

#[cfg(test)]
use crate::Document;
use crate::ViewId;
use anyhow::{ensure, Context};
use editor_core::{
    chars::char_is_word, regex::Regex, Assoc, ChangeSet, Range, Rope, Selection, Transaction, Uri,
};
use lsp_client::{lsp, LanguageServerId, OffsetEncoding};

pub(super) struct MirroredEdit {
    pub(super) combined: Transaction,
    pub(super) catchup: Transaction,
}

#[derive(Clone)]
pub(super) struct Session {
    pub(super) view: ViewId,
    pub(super) server: LanguageServerId,
    pub(super) uri: Option<Uri>,
    pub(super) ranges: Vec<Range>,
    pub(super) leader: usize,
    pattern: Option<Regex>,
    extra_word_chars: Vec<char>,
}

impl Session {
    #[cfg(test)]
    fn new(
        doc: &Document,
        view: ViewId,
        server: LanguageServerId,
        cursor: usize,
        response: lsp::LinkedEditingRanges,
        encoding: OffsetEncoding,
    ) -> anyhow::Result<Self> {
        Self::from_text(
            doc.text(),
            doc.uri(),
            view,
            server,
            cursor,
            response,
            encoding,
        )
    }

    pub(super) fn from_text(
        text: &Rope,
        uri: Option<Uri>,
        view: ViewId,
        server: LanguageServerId,
        cursor: usize,
        response: lsp::LinkedEditingRanges,
        encoding: OffsetEncoding,
    ) -> anyhow::Result<Self> {
        ensure!(
            response.ranges.len() >= 2,
            "Language server returned fewer than two linked ranges"
        );
        let mut ranges = Vec::with_capacity(response.ranges.len());
        for range in response.ranges {
            ensure!(
                range.start < range.end,
                "Language server returned an empty or reversed linked range"
            );
            let converted = lsp_client::util::lsp_range_to_range(text, range, encoding)
                .context("Language server returned an invalid linked range")?;
            ensure!(
                lsp_client::util::pos_to_lsp_pos(text, converted.from(), encoding) == range.start
                    && lsp_client::util::pos_to_lsp_pos(text, converted.to(), encoding)
                        == range.end,
                "Language server returned an invalid linked range position"
            );
            ranges.push(converted);
        }
        ranges.sort_by_key(Range::from);
        ensure!(
            ranges.windows(2).all(|pair| pair[0].to() <= pair[1].from()),
            "Language server returned overlapping linked ranges"
        );
        let name = ranges[0].fragment(text.slice(..)).to_string();
        ensure!(
            ranges
                .iter()
                .all(|range| range.fragment(text.slice(..)) == name.as_str()),
            "Language server returned linked ranges with different contents"
        );
        let leader = ranges
            .iter()
            .position(|range| range.from() <= cursor && cursor < range.to())
            .or_else(|| ranges.iter().position(|range| cursor == range.to()))
            .context("Language server returned linked ranges outside the cursor")?;
        let pattern = response
            .word_pattern
            .map(|pattern| Regex::new(&format!(r"\A(?:{pattern})\z")))
            .transpose()
            .context("Language server returned an unsupported linked editing word pattern")?;
        let mut extra_word_chars: Vec<_> = name
            .chars()
            .filter(|&c| !char_is_word(c) && !c.is_whitespace() && !c.is_control())
            .collect();
        extra_word_chars.sort_unstable();
        extra_word_chars.dedup();
        let session = Self {
            view,
            server,
            uri,
            ranges,
            leader,
            pattern,
            extra_word_chars,
        };
        ensure!(
            session.valid_word(&name),
            "Linked range contents do not match the word pattern"
        );
        Ok(session)
    }

    fn valid_word(&self, text: &str) -> bool {
        // Empty intermediate names allow deleting a name and typing its replacement.
        text.is_empty()
            || self.pattern.as_ref().map_or_else(
                || {
                    text.chars().all(|c| {
                        char_is_word(c)
                            || matches!(c, '-' | ':' | '.' | '$')
                            || self.extra_word_chars.contains(&c)
                    })
                },
                |pattern| pattern.is_match(text),
            )
    }

    pub(super) fn activate(&mut self, view: ViewId, cursors: &[usize]) -> bool {
        if view != self.view {
            return false;
        }
        let leader = self.ranges[self.leader];
        if cursors
            .iter()
            .any(|&cursor| leader.from() <= cursor && cursor <= leader.to())
        {
            return true;
        }
        if let Some(leader) = self
            .ranges
            .iter()
            .position(|range| cursors.iter().any(|&cursor| range.contains(cursor)))
        {
            self.leader = leader;
            return true;
        }
        false
    }

    pub(super) fn contains_cursor(&self, cursor: usize) -> bool {
        self.ranges[self.leader].to() == cursor
            || self.ranges.iter().any(|range| range.contains(cursor))
    }

    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.ranges
            .iter()
            .any(|range| other.ranges.iter().any(|other| range.overlaps(other)))
    }

    /// Project cached names through a completion's restoration to its checkpoint.
    pub(super) fn project(&mut self, text: &Rope, changes: &ChangeSet) -> Option<()> {
        if changes.is_empty() {
            return Some(());
        }
        if changes.changes_iter().any(|(from, to, _)| {
            self.ranges.iter().any(|range| {
                (from < range.from() && range.from() < to) || (from < range.to() && range.to() < to)
            })
        }) {
            return None;
        }
        let ranges: Vec<_> = self
            .ranges
            .iter()
            .map(|range| {
                Range::new(
                    changes.map_pos(range.from(), Assoc::Before),
                    changes.map_pos(range.to(), Assoc::After),
                )
            })
            .collect();
        if ranges.windows(2).any(|pair| pair[0].to() > pair[1].from()) {
            return None;
        }
        let name = ranges[0].fragment(text.slice(..));
        if !self.valid_word(&name)
            || ranges
                .iter()
                .any(|range| range.fragment(text.slice(..)) != name)
        {
            return None;
        }
        self.ranges = ranges;
        Some(())
    }

    /// Map the name through direct edits, recording which occurrences the user edited.
    fn plan(
        &self,
        changed: &Rope,
        changes: &[DirectEdit],
        cursors: &[(Range, usize)],
        allow_outside: bool,
    ) -> Option<Plan> {
        // An edit changes the length of its occurrence and shifts later occurrences.
        let mut lengths = vec![None; self.ranges.len()];
        let mut shifts = vec![0; self.ranges.len() + 1];
        for &DirectEdit { from, to, delta } in changes {
            let first = self.ranges.partition_point(|range| range.to() <= from);
            let owner = if from == to {
                // Insertion at a boundary belongs to the active occurrence first.
                let leader = self.ranges[self.leader];
                if leader.from() <= from && from <= leader.to() {
                    Some(self.leader)
                } else {
                    self.ranges
                        .iter()
                        .position(|range| range.from() <= from && from <= range.to())
                }
            } else if let Some(range) = self.ranges.get(first).filter(|range| range.from() < to) {
                if from < range.from() || to > range.to() {
                    return None;
                }
                Some(first)
            } else {
                None
            };
            if let Some(owner) = owner {
                if cursors.len() == 1 && owner != self.leader {
                    return None;
                }
                *lengths[owner].get_or_insert(0) += delta;
                shifts[owner + 1] += delta;
            } else if allow_outside {
                shifts[first] += delta;
            } else {
                return None;
            }
        }

        let mut shift = 0;
        let ranges: Vec<_> = self
            .ranges
            .iter()
            .zip(shifts)
            .zip(&lengths)
            .map(|((range, adjustment), length)| {
                shift += adjustment;
                let start = range.from().checked_add_signed(shift)?;
                let length = (range.to() - range.from()).checked_add_signed(length.unwrap_or(0))?;
                Some(Range::new(start, start + length))
            })
            .collect::<Option<_>>()?;

        let edited = |index: usize| lengths[index].is_some();
        let value = if let Some(first) = lengths.iter().position(Option::is_some) {
            let value = ranges[first].fragment(changed.slice(..)).to_string();
            if !self.valid_word(&value)
                || ranges.iter().enumerate().any(|(index, range)| {
                    edited(index) && range.fragment(changed.slice(..)) != value
                })
            {
                return None;
            }
            Some(value)
        } else {
            None
        };

        // Preserve the caret at the end of a name even if a mirror starts there.
        let mut has_cursor = false;
        let mut active = Vec::new();
        for (index, &(range, cursor)) in cursors.iter().enumerate() {
            let leader = ranges[self.leader];
            let occurrence = if leader.from() <= cursor && cursor <= leader.to() {
                Some(self.leader)
            } else {
                ranges
                    .iter()
                    .position(|range| range.from() <= cursor && cursor <= range.to())
            };
            if let Some(occurrence) = occurrence {
                let name = ranges[occurrence];
                let relative = if name.contains_range(&range) {
                    Range::new(range.anchor - name.from(), range.head - name.from())
                } else if range.is_single_grapheme(changed.slice(..)) {
                    Range::point(cursor - name.from())
                } else {
                    continue;
                };
                has_cursor = true;
                if edited(occurrence) {
                    active.push((index, occurrence, relative));
                }
            }
        }
        if !has_cursor {
            return None;
        }
        let replace = ranges
            .iter()
            .enumerate()
            .map(|(index, range)| {
                value.as_deref().is_some_and(|value| {
                    !edited(index) && range.fragment(changed.slice(..)) != value
                })
            })
            .collect();
        Some(Plan {
            ranges,
            value,
            replace,
            active,
        })
    }
}

struct DirectEdit {
    from: usize,
    to: usize,
    delta: isize,
}

struct Plan {
    ranges: Vec<Range>,
    value: Option<String>,
    replace: Vec<bool>,
    active: Vec<(usize, usize, Range)>,
}

/// Apply all groups against the same source edit so an occurrence is written at most once.
pub(super) fn mirror(
    sessions: &mut Vec<Session>,
    text: &Rope,
    selection: &Selection,
    source: &Transaction,
    allow_outside: bool,
) -> Option<MirroredEdit> {
    if sessions.is_empty() || source.changes().is_empty() {
        return None;
    }
    let mut changed = text.clone();
    source.apply(&mut changed);
    let selection = source
        .selection()
        .cloned()
        .unwrap_or_else(|| selection.clone().map(source.changes()));
    let changes: Vec<_> = source
        .changes_iter()
        .map(|(from, to, inserted)| DirectEdit {
            from,
            to,
            delta: inserted.map_or(0, |text| text.chars().count()) as isize - (to - from) as isize,
        })
        .collect();
    let cursors: Vec<_> = selection
        .iter()
        .map(|range| (*range, range.cursor(changed.slice(..))))
        .collect();
    let mut plans = Vec::with_capacity(sessions.len());
    sessions.retain(|session| {
        if let Some(plan) = session.plan(&changed, &changes, &cursors, allow_outside) {
            plans.push(plan);
            true
        } else {
            false
        }
    });
    let mut occurrences: Vec<_> = plans
        .iter()
        .enumerate()
        .flat_map(|(group, plan)| {
            plan.ranges
                .iter()
                .enumerate()
                .map(move |(index, range)| (*range, group, index))
        })
        .collect();
    // Use original range order to break ties after adjacent names are deleted.
    occurrences.sort_by_key(|(range, group, index)| {
        (
            range.from(),
            sessions[*group].ranges[*index].from(),
            *group,
            *index,
        )
    });
    if occurrences
        .windows(2)
        .any(|pair| pair[0].0.to() > pair[1].0.from())
    {
        sessions.clear();
        return None;
    }

    let mut edits = Vec::new();
    let mut shift = 0;
    for (range, group, index) in occurrences {
        let plan = &plans[group];
        let length = if plan.replace[index] {
            let value = plan.value.as_deref().unwrap();
            edits.push((range.from(), range.to(), Some(value.into())));
            value.chars().count()
        } else {
            range.to() - range.from()
        };
        let start = range.from().checked_add_signed(shift)?;
        sessions[group].ranges[index] = Range::new(start, start + length);
        shift += length as isize - (range.to() - range.from()) as isize;
    }

    if edits.is_empty() {
        return None;
    }
    let mirror = Transaction::change(&changed, edits.into_iter());
    let mut cursors = selection
        .clone()
        .map_no_normalize(mirror.changes())
        .ranges()
        .to_vec();
    for (session, plan) in sessions.iter().zip(plans) {
        for (index, occurrence, relative) in plan.active {
            let start = session.ranges[occurrence].from();
            cursors[index] = Range::new(start + relative.anchor, start + relative.head);
        }
    }
    let catchup = mirror.with_selection(Selection::new(cursors.into(), selection.primary_index()));
    Some(MirroredEdit {
        combined: source.clone().compose(catchup.clone()),
        catchup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(ranges: &[(u32, u32)]) -> lsp::LinkedEditingRanges {
        lsp::LinkedEditingRanges {
            ranges: ranges
                .iter()
                .map(|&(from, to)| {
                    lsp::Range::new(lsp::Position::new(0, from), lsp::Position::new(0, to))
                })
                .collect(),
            word_pattern: None,
        }
    }

    #[tokio::test]
    async fn adjacent_names_can_be_deleted_and_retyped_from_either_occurrence() {
        let (editor, _dir) = crate::editor::tests::editor("#[|a]#a");
        let (view, doc) = current_ref!(editor);
        for leader in [0, 1] {
            let session = Session::new(
                doc,
                view.id,
                Default::default(),
                leader,
                response(&[(0, 1), (1, 2)]),
                OffsetEncoding::Utf16,
            )
            .unwrap();
            assert_eq!(session.leader, leader);
            let mut sessions = vec![session];
            let mut text = doc.text().clone();
            let delete = Transaction::change(&text, [(leader, leader + 1, None)].into_iter())
                .with_selection(Selection::point(leader));
            mirror(
                &mut sessions,
                &text,
                &Selection::point(leader),
                &delete,
                false,
            )
            .unwrap()
            .combined
            .apply(&mut text);
            assert_eq!(text, "");
            let insert = Transaction::insert(&text, &Selection::point(0), "x".into())
                .with_selection(Selection::point(1));
            let mirrored =
                mirror(&mut sessions, &text, &Selection::point(0), &insert, false).unwrap();
            mirrored.combined.apply(&mut text);
            assert_eq!(text, "xx");
            assert_eq!(
                mirrored.combined.selection(),
                Some(&Selection::point(leader + 1))
            );
            assert_eq!(sessions[0].ranges, vec![Range::new(0, 1), Range::new(1, 2)]);
            let cursor = leader + 1;
            let insert = Transaction::insert(&text, &Selection::point(cursor), "y".into())
                .with_selection(Selection::point(cursor + 1));
            let mirrored = mirror(
                &mut sessions,
                &text,
                &Selection::point(cursor),
                &insert,
                false,
            )
            .unwrap();
            mirrored.combined.apply(&mut text);
            assert_eq!(text, "xyxy");
            assert_eq!(
                mirrored.combined.selection(),
                Some(&Selection::point(if leader == 0 { 2 } else { 4 }))
            );
        }
    }

    #[tokio::test]
    async fn agreeing_cursors_mirror_to_an_untouched_occurrence() {
        let (editor, _dir) = crate::editor::tests::editor("t#[|a]#g tag tag");
        let (view, doc) = current_ref!(editor);
        let mut sessions = vec![Session::new(
            doc,
            view.id,
            Default::default(),
            1,
            response(&[(0, 3), (4, 7), (8, 11)]),
            OffsetEncoding::Utf16,
        )
        .unwrap()];
        let selection = Selection::point(1).push(Range::point(5));
        let source = Transaction::insert(doc.text(), &selection, "x".into());
        let mut text = doc.text().clone();
        let mirrored = mirror(&mut sessions, &text, &selection, &source, true).unwrap();
        mirrored.combined.apply(&mut text);
        assert_eq!(text, "txag txag txag");
        assert_eq!(mirrored.combined.selection().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn missing_word_patterns_preserve_punctuation_in_server_selected_names() {
        let (editor, _dir) = crate::editor::tests::editor("#[|m]#y-tag my-tag");
        let (view, doc) = current_ref!(editor);
        let session = Session::new(
            doc,
            view.id,
            Default::default(),
            2,
            response(&[(0, 6), (7, 13)]),
            OffsetEncoding::Utf16,
        )
        .unwrap();
        let mut sessions = vec![session];
        let mut text = doc.text().clone();
        let insert = Transaction::insert(&text, &Selection::point(2), "-".into());
        mirror(&mut sessions, &text, &Selection::point(2), &insert, false)
            .unwrap()
            .combined
            .apply(&mut text);
        assert_eq!(text, "my--tag my--tag");
        assert!(!sessions[0].valid_word("my tag"));
        assert!(!sessions[0].valid_word("my<tag"));
    }
}
