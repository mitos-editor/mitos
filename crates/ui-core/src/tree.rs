//! Retained expansion state and lazy, depth-first rows for hierarchical views.

use std::{collections::HashSet, hash::Hash};

/// Node identities must be stable across reloads. Children are requested only for
/// expanded nodes, so a collapsed subtree need not be loaded or kept in memory.
#[derive(Debug, Clone)]
pub struct Tree<K> {
    expanded: HashSet<K>,
}

impl<K> Default for Tree<K> {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
        }
    }
}

impl<K: Eq + Hash> Tree<K> {
    pub fn is_expanded(&self, key: &K) -> bool {
        self.expanded.contains(key)
    }

    pub fn toggle(&mut self, key: K) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
    }

    pub fn set_expanded(&mut self, key: K, expanded: bool) -> bool {
        if expanded {
            self.expanded.insert(key)
        } else {
            self.expanded.remove(&key)
        }
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.expanded.is_empty();
        self.expanded.clear();
        changed
    }

    /// Flatten a forest in sibling order, keeping each subtree next to its parent.
    /// The loader returns no children for leaves. Collapsing a parent preserves
    /// its descendants' expansion state for the next time it is opened.
    pub fn rows<T, E>(
        &self,
        roots: Vec<T>,
        key: impl Fn(&T) -> &K,
        mut children: impl FnMut(&T) -> Result<Vec<T>, E>,
    ) -> Result<Vec<(T, usize)>, E> {
        let mut pending: Vec<_> = roots.into_iter().rev().map(|node| (node, 0)).collect();
        let mut rows = Vec::new();
        while let Some((node, depth)) = pending.pop() {
            if self.is_expanded(key(&node)) {
                pending.extend(
                    children(&node)?
                        .into_iter()
                        .rev()
                        .map(|child| (child, depth + 1)),
                );
            }
            rows.push((node, depth));
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_is_lazy_ordered_and_retained_below_collapsed_parents() {
        let mut tree = Tree::default();
        tree.toggle(1);
        tree.toggle(2);
        let rows = |tree: &Tree<i32>| {
            tree.rows(
                vec![1, 5],
                |n| n,
                |n| {
                    Ok::<_, ()>(match n {
                        1 => vec![2, 4],
                        2 => vec![3],
                        _ => panic!("loaded a collapsed node"),
                    })
                },
            )
            .unwrap()
        };
        assert_eq!(rows(&tree), [(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)]);
        tree.toggle(1);
        assert_eq!(rows(&tree), [(1, 0), (5, 0)]);
        tree.toggle(1);
        assert_eq!(rows(&tree), [(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)]);
    }
}
