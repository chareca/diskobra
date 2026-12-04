//! The items that the user selected, the same in all the views.

use engine::{NodeId, Tree};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Selection {
    picked: BTreeSet<NodeId>,
    /// The picked nodes that are not inside another picked node.
    top: Vec<NodeId>,
    bytes: u64,
}

impl Selection {
    pub fn top(&self) -> &[NodeId] {
        &self.top
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The node or a directory around it is selected.
    pub fn covers(&self, tree: &Tree, node: NodeId) -> bool {
        self.picked.contains(&node) || self.inherits(tree, node)
    }

    /// A directory around the node is selected.
    pub fn inherits(&self, tree: &Tree, node: NodeId) -> bool {
        std::iter::successors(tree.parent(node), |&n| tree.parent(n)).any(|n| self.picked.contains(&n))
    }

    /// Selects or deselects the nodes. `sets` are the known sets of duplicates.
    ///
    /// The last copy of a set cannot stay selected. The result is the copy that the function kept.
    pub fn set(&mut self, tree: &Tree, sets: &[Vec<NodeId>], nodes: &[NodeId], on: bool) -> Option<NodeId> {
        for &node in nodes {
            if !on {
                self.picked.remove(&node);
            } else if node != Tree::ROOT && !tree.is_removed(node) {
                self.picked.insert(node);
            }
        }
        let kept = self.keep_copies(tree, sets, nodes);
        self.refresh(tree);
        kept
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Call this function after a change of the tree.
    pub fn refresh(&mut self, tree: &Tree) {
        self.picked.retain(|&n| !tree.is_removed(n));
        self.top = self.picked.iter().copied().filter(|&n| !self.inherits(tree, n)).collect();
        self.top.sort_by_key(|&n| std::cmp::Reverse(tree.size(n)));
        self.bytes = self.top.iter().map(|&n| tree.size(n)).sum();
    }

    /// Makes sure that each set keeps one copy, if the user selected a copy itself and not only its directory.
    fn keep_copies(&mut self, tree: &Tree, sets: &[Vec<NodeId>], last: &[NodeId]) -> Option<NodeId> {
        let mut kept = None;
        for set in sets {
            let copies = || set.iter().copied().filter(|&n| !tree.is_removed(n));
            if !copies().all(|n| self.covers(tree, n)) {
                continue;
            }
            let own = || copies().filter(|&n| !self.inherits(tree, n));
            // The item of the last click goes out first.
            if let Some(copy) = own().find(|n| last.contains(n)).or_else(|| own().next()) {
                self.picked.remove(&copy);
                kept = Some(copy);
            }
        }
        kept
    }
}
