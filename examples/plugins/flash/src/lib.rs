use std::collections::BTreeSet;

wit_bindgen::generate!({ path: "wit", world: "motion-plugin" });

use exports::mitos::plugin::motions::{
    Edge, Guest, Jump, Key, Label, LineMotion, Outcome, Preview, Viewport,
};
use exports::mitos::plugin::registration;
use mitos::plugin::motion_registry::{CharMotion, Motion, register_motion};

struct Flash;

const MOTIONS: &[(&str, &str, CharMotion)] = &[
    (
        "forward",
        "Extend forward to a labelled character match.",
        CharMotion::Forward,
    ),
    (
        "backward",
        "Extend backward to a labelled character match.",
        CharMotion::Backward,
    ),
    (
        "forward-till",
        "Extend forward to just before a labelled character match.",
        CharMotion::ForwardTill,
    ),
    (
        "backward-till",
        "Extend backward to just after a labelled character match.",
        CharMotion::BackwardTill,
    ),
];

impl registration::Guest for Flash {
    fn register() {
        for (name, description, kind) in MOTIONS {
            register_motion(&Motion {
                name: (*name).into(),
                description: (*description).into(),
                multi_selection: Some(*kind),
            });
        }
    }
}

impl Guest for Flash {
    fn step(
        name: String,
        view: Viewport,
        mut query: String,
        input: Key,
    ) -> Result<Outcome, String> {
        let (_, _, kind) = MOTIONS
            .iter()
            .find(|(command, _, _)| *command == name)
            .ok_or_else(|| format!("unknown Flash motion '{name}'"))?;
        let (forward, till) = match kind {
            CharMotion::Forward => (true, false),
            CharMotion::ForwardTill => (true, true),
            CharMotion::Backward => (false, false),
            CharMotion::BackwardTill => (false, true),
        };
        let text = view.text.chars().collect::<Vec<_>>();
        let cursor = (view.cursor - view.offset) as usize;
        match input {
            Key::Enter => {
                return Ok(Outcome::Line(match (forward, till) {
                    (true, false) => LineMotion::EndWithNewline,
                    (true, true) => LineMotion::End,
                    (false, false) => LineMotion::Start,
                    (false, true) => LineMotion::FirstNonblank,
                }));
            }
            Key::Backspace => {
                query.pop();
            }
            Key::Character(character) => {
                let ch = char::from_u32(character).ok_or("invalid character")?;
                if let Some((start, _)) = labelled(&text, cursor, forward, &query, &view.alphabet)
                    .into_iter()
                    .find(|&(_, label)| label == character)
                {
                    let last = start + query.chars().count() - 1;
                    let (position, edge) = match (forward, till) {
                        (true, true) => (start, Edge::Before),
                        (true, false) => (last, Edge::At),
                        (false, true) => (last, Edge::After),
                        (false, false) => (start, Edge::At),
                    };
                    return Ok(Outcome::Jump(Jump {
                        position: view.offset + position as u32,
                        edge,
                    }));
                }
                query.push(ch);
            }
        }
        if query.is_empty() || query.len() > 64 {
            return Ok(Outcome::Cancel);
        }
        let last = query.chars().count() - 1;
        let labels = labelled(&text, cursor, forward, &query, &view.alphabet)
            .into_iter()
            .map(|(start, character)| Label {
                position: view.offset + (start + last) as u32,
                character,
            })
            .collect::<Vec<_>>();
        if labels.is_empty() {
            return Ok(Outcome::Cancel);
        }
        Ok(Outcome::Preview(Preview { query, labels }))
    }
}

/// A label never shadows the next character of any candidate, so typing that
/// character can refine the search even when the candidate itself has no label.
fn labelled(
    text: &[char],
    cursor: usize,
    forward: bool,
    query: &str,
    alphabet: &[u32],
) -> Vec<(usize, u32)> {
    let query = query.chars().collect::<Vec<_>>();
    if query.is_empty() {
        return Vec::new();
    }
    let mut starts = Vec::new();
    let mut trailing = BTreeSet::new();
    for (index, window) in text.windows(query.len()).enumerate() {
        let in_direction = if forward {
            index > cursor
        } else {
            index + query.len() <= cursor
        };
        if in_direction && window == query {
            starts.push(index);
            if let Some(&next) = text.get(index + query.len()) {
                trailing.insert(next as u32);
            }
        }
    }
    if !forward {
        starts.reverse();
    }
    starts
        .into_iter()
        .zip(alphabet.iter().copied().filter(|ch| trailing.insert(*ch)))
        .collect()
}

export!(Flash);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_direction_and_do_not_steal_refinement_keys() {
        let text = "z界q 界a 界界".chars().collect::<Vec<_>>();
        let alphabet = ['a' as u32, 's' as u32, 'q' as u32, 'd' as u32, 'e' as u32];
        assert_eq!(
            labelled(&text, 0, true, "界", &alphabet),
            [(1, 's' as u32), (4, 'd' as u32), (7, 'e' as u32)]
        );
        assert_eq!(
            labelled(&text, 8, false, "界", &alphabet),
            [(7, 's' as u32), (4, 'd' as u32), (1, 'e' as u32)]
        );
        assert_eq!(
            labelled(&text, 0, true, "界q", &alphabet),
            [(1, 'a' as u32)]
        );
    }
}
