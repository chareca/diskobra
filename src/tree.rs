//! The result of a scan: a compact tree of files and directories.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub type NodeId = u32;

const NONE: NodeId = NodeId::MAX;

/// One directory entry, before it is in the tree.
pub struct Entry<'a> {
    pub name: &'a OsStr,
    /// Bytes on the disk, not the length of the file.
    pub size: u64,
    /// Unix time in seconds.
    pub modified: i64,
    pub inode: u64,
    pub is_dir: bool,
}

/// An item as the scan found it. A removal refuses an item that is now different.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub inode: u64,
    /// Unix time in seconds.
    pub modified: i64,
    pub is_dir: bool,
    /// The volume of the scan root.
    pub volume: String,
}

struct Node {
    size: u64,
    modified: i64,
    inode: u64,
    name_start: usize,
    name_len: u32,
    parent: NodeId,
    first_child: NodeId,
    next_sibling: NodeId,
    files: u32,
    is_dir: bool,
    removed: bool,
    cloud: bool,
    unread: bool,
}

/// A scanner adds the nodes with `push`, parents first. Then it calls `finish`.
pub struct Tree {
    nodes: Vec<Node>,
    names: Vec<u8>,
    /// The identity of the scanned volume. The scanner sets it. If it is empty, a removal refuses all items.
    pub(crate) volume: String,
    /// The files with more than one name (hard links), by inode. Only one of the names has the size.
    links: HashMap<u64, Vec<NodeId>>,
}

impl Tree {
    pub const ROOT: NodeId = 0;

    pub fn new(root: &Path) -> Self {
        let mut tree = Self { nodes: Vec::new(), names: Vec::new(), volume: String::new(), links: HashMap::new() };
        tree.add(NONE, &Entry { name: root.as_os_str(), size: 0, modified: 0, inode: 0, is_dir: true });
        tree
    }

    fn add(&mut self, parent: NodeId, entry: &Entry) -> NodeId {
        let id = NodeId::try_from(self.nodes.len()).expect("a tree has fewer than 2^32 nodes");
        let name = entry.name.as_bytes();
        self.nodes.push(Node {
            size: entry.size,
            modified: entry.modified,
            inode: entry.inode,
            name_start: self.names.len(),
            name_len: name.len() as u32,
            parent,
            first_child: NONE,
            next_sibling: NONE,
            files: u32::from(!entry.is_dir),
            is_dir: entry.is_dir,
            removed: false,
            cloud: false,
            unread: false,
        });
        self.names.extend_from_slice(name);
        id
    }

    pub fn push(&mut self, parent: NodeId, entry: &Entry) -> NodeId {
        let id = self.add(parent, entry);
        self.nodes[id as usize].next_sibling = self.nodes[parent as usize].first_child;
        self.nodes[parent as usize].first_child = id;
        id
    }

    /// Call this before `finish`: the content of this node is only in the cloud, so its size is 0.
    pub fn set_cloud(&mut self, id: NodeId) {
        self.nodes[id as usize].cloud = true;
    }

    /// Call this before `finish`: the file has more than one name. Its size counts one time.
    pub fn set_link(&mut self, id: NodeId) {
        let names = self.links.entry(self.node(id).inode).or_default();
        if !names.is_empty() {
            self.nodes[id as usize].size = 0;
        }
        names.push(id);
    }

    /// True if the tree already has a name of this file.
    pub(crate) fn has_link(&self, inode: u64) -> bool {
        self.links.contains_key(&inode)
    }

    /// Call this before `finish`: the scan could not read all the content of this directory.
    pub fn set_unread(&mut self, id: NodeId) {
        self.nodes[id as usize].unread = true;
    }

    /// Adds the sizes to the parents and puts the largest children first.
    pub fn finish(&mut self) {
        // A growing list can keep twice the memory that it needs.
        self.nodes.shrink_to_fit();
        self.names.shrink_to_fit();
        // A parent always has a lower ID than its children.
        for id in (1..self.nodes.len()).rev() {
            let (size, files, cloud, unread, parent) = {
                let n = &self.nodes[id];
                (n.size, n.files, n.cloud, n.unread, n.parent as usize)
            };
            self.nodes[parent].size += size;
            self.nodes[parent].files += files;
            self.nodes[parent].cloud |= cloud;
            self.nodes[parent].unread |= unread;
        }
        let mut children = Vec::new();
        for id in 0..self.nodes.len() as NodeId {
            self.sort_children(id, &mut children);
        }
    }

    /// `children` is a buffer, so that a large tree does not allocate memory for each directory.
    fn sort_children(&mut self, id: NodeId, children: &mut Vec<NodeId>) {
        children.clear();
        children.extend(self.children(id).filter(|&c| !self.is_removed(c)));
        children.sort_unstable_by_key(|&c| (std::cmp::Reverse(self.size(c)), c));
        let mut next = NONE;
        for &child in children.iter().rev() {
            self.nodes[child as usize].next_sibling = next;
            next = child;
        }
        self.nodes[id as usize].first_child = next;
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    /// The name of the entry. The name of the root is its full path.
    pub fn name(&self, id: NodeId) -> &OsStr {
        let n = self.node(id);
        OsStr::from_bytes(&self.names[n.name_start..n.name_start + n.name_len as usize])
    }

    /// Bytes on the disk, with all the content of a directory.
    pub fn size(&self, id: NodeId) -> u64 {
        self.node(id).size
    }

    /// The number of files in the directory, or 1 for a file.
    pub fn files(&self, id: NodeId) -> u32 {
        self.node(id).files
    }

    pub fn modified(&self, id: NodeId) -> i64 {
        self.node(id).modified
    }

    pub fn is_dir(&self, id: NodeId) -> bool {
        self.node(id).is_dir
    }

    /// True if this node, or something in it, is only in the cloud. It is not empty, also if its size is 0.
    pub fn is_in_cloud(&self, id: NodeId) -> bool {
        self.node(id).cloud
    }

    /// True if the scan could not read all the content of this directory. Nobody knows if it is safe to remove. This
    /// stays true until the next scan.
    pub fn is_unread(&self, id: NodeId) -> bool {
        self.node(id).unread
    }

    pub fn is_removed(&self, id: NodeId) -> bool {
        self.node(id).removed
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        Some(self.node(id).parent).filter(|&p| p != NONE)
    }

    /// The children, largest first.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let link = |id: NodeId| Some(id).filter(|&c| c != NONE);
        std::iter::successors(link(self.node(id).first_child), move |&c| link(self.node(c).next_sibling))
    }

    /// All the nodes that are not removed.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len() as NodeId).filter(|&id| !self.node(id).removed)
    }

    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut names: Vec<_> = std::iter::successors(Some(id), |&i| self.parent(i)).map(|i| self.name(i)).collect();
        names.reverse();
        names.into_iter().collect()
    }

    /// The node of an absolute path below the root.
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        let relative = path.strip_prefix(Path::new(self.name(Self::ROOT))).ok()?;
        relative
            .components()
            .try_fold(Self::ROOT, |dir, part| self.children(dir).find(|&c| self.name(c) == part.as_os_str()))
    }

    pub fn item(&self, id: NodeId) -> Item {
        let n = self.node(id);
        Item {
            path: self.path(id),
            inode: n.inode,
            modified: n.modified,
            is_dir: n.is_dir,
            volume: self.volume.clone(),
        }
    }

    /// Removes nodes and their content from the tree, not from the disk.
    pub fn remove(&mut self, ids: &[NodeId]) {
        let (mut changed, mut links) = (HashSet::new(), Vec::new());
        for &id in ids {
            if id == Self::ROOT || self.is_removed(id) {
                continue;
            }
            let (size, files) = (self.size(id), self.files(id));
            let mut ancestor = self.parent(id);
            while let Some(a) = ancestor {
                self.nodes[a as usize].size -= size;
                self.nodes[a as usize].files -= files;
                changed.insert(a);
                ancestor = self.parent(a);
            }
            let mut pending = vec![id];
            while let Some(n) = pending.pop() {
                self.nodes[n as usize].removed = true;
                if !self.is_dir(n) && self.size(n) > 0 && self.links.contains_key(&self.node(n).inode) {
                    links.push(n);
                }
                pending.extend(self.children(n).filter(|&c| !self.is_removed(c)));
            }
        }
        // The disk keeps the content of a file until its last name is gone, so a different name gets the size.
        for removed in links {
            let size = self.size(removed);
            let names = &self.links[&self.node(removed).inode];
            let mut next = names.iter().copied().find(|&n| !self.is_removed(n));
            while let Some(n) = next {
                self.nodes[n as usize].size += size;
                next = self.parent(n);
                changed.extend(next);
            }
        }
        // The deepest directories are first, because the mark of a parent comes from its children.
        let mut changed: Vec<_> = changed.into_iter().collect();
        changed.sort_unstable_by(|a, b| b.cmp(a));
        let mut children = Vec::new();
        for id in changed {
            self.sort_children(id, &mut children);
            self.nodes[id as usize].cloud = children.iter().any(|&c| self.is_in_cloud(c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Tree {
        let mut t = Tree::new(Path::new("/r"));
        let mut add = |parent, name: &str, size, is_dir| {
            t.push(parent, &Entry { name: OsStr::new(name), size, modified: 1, inode: 1, is_dir })
        };
        let a = add(Tree::ROOT, "a", 0, true);
        add(Tree::ROOT, "big", 50, false);
        add(a, "x", 10, false);
        add(a, "y", 20, false);
        t.finish();
        t
    }

    #[test]
    fn adds_sizes_and_sorts_children() {
        let t = sample();
        assert_eq!((t.size(Tree::ROOT), t.files(Tree::ROOT)), (80, 3));
        let names: Vec<_> = t.children(Tree::ROOT).map(|c| t.name(c).to_owned()).collect();
        assert_eq!(names, ["big", "a"]);
        let y = t.find(Path::new("/r/a/y")).unwrap();
        assert_eq!(t.path(y), Path::new("/r/a/y"));
        assert_eq!(t.find(Path::new("/other")), None);
    }

    #[test]
    fn a_directory_with_cloud_content_is_not_empty() {
        let mut t = Tree::new(Path::new("/r"));
        let add = |t: &mut Tree, parent, is_dir| {
            t.push(parent, &Entry { name: OsStr::new("n"), size: 0, modified: 1, inode: 1, is_dir })
        };
        let (drive, local) = (add(&mut t, Tree::ROOT, true), add(&mut t, Tree::ROOT, true));
        let document = add(&mut t, drive, false);
        t.set_cloud(document);
        t.finish();
        assert!(t.is_in_cloud(document) && t.is_in_cloud(drive) && !t.is_in_cloud(local));
        t.remove(&[document]);
        assert!(!t.is_in_cloud(drive) && !t.is_in_cloud(Tree::ROOT));
    }

    #[test]
    fn a_directory_around_unread_content_is_unread() {
        let mut t = Tree::new(Path::new("/r"));
        let add = |t: &mut Tree, parent| {
            t.push(parent, &Entry { name: OsStr::new("n"), size: 0, modified: 1, inode: 1, is_dir: true })
        };
        let (data, other) = (add(&mut t, Tree::ROOT), add(&mut t, Tree::ROOT));
        let secret = add(&mut t, data);
        t.set_unread(secret);
        t.finish();
        assert!(t.is_unread(secret) && t.is_unread(data) && !t.is_unread(other));
    }

    #[test]
    fn a_file_keeps_its_size_until_its_last_name_is_gone() {
        let mut t = Tree::new(Path::new("/r"));
        let add = |t: &mut Tree, parent, inode, is_dir| {
            t.push(parent, &Entry { name: OsStr::new("n"), size: 40, modified: 1, inode, is_dir })
        };
        let (a, b) = (add(&mut t, Tree::ROOT, 7, false), add(&mut t, Tree::ROOT, 7, false));
        t.set_link(a);
        t.set_link(b);
        t.finish();
        assert_eq!((t.size(a), t.size(b), t.size(Tree::ROOT)), (40, 0, 40));
        t.remove(&[a]);
        assert_eq!((t.size(b), t.size(Tree::ROOT)), (40, 40));
        t.remove(&[b]);
        assert_eq!(t.size(Tree::ROOT), 0);
    }

    #[test]
    fn remove_keeps_the_largest_children_first() {
        let mut t = Tree::new(Path::new("/r"));
        let add = |t: &mut Tree, parent, size, is_dir| {
            t.push(parent, &Entry { name: OsStr::new("n"), size, modified: 1, inode: 1, is_dir })
        };
        let movies = add(&mut t, Tree::ROOT, 0, true);
        let film = add(&mut t, movies, 90, false);
        add(&mut t, movies, 1, false);
        let other = add(&mut t, Tree::ROOT, 10, false);
        t.finish();
        assert_eq!(t.children(Tree::ROOT).next(), Some(movies));
        t.remove(&[film]);
        assert_eq!(t.children(Tree::ROOT).collect::<Vec<_>>(), [other, movies]);
    }

    #[test]
    fn remove_updates_all_ancestors() {
        let mut t = sample();
        let a = t.find(Path::new("/r/a")).unwrap();
        let x = t.find(Path::new("/r/a/x")).unwrap();
        t.remove(&[x, x]);
        assert_eq!((t.size(a), t.size(Tree::ROOT), t.files(a)), (20, 70, 1));
        t.remove(&[x, a]);
        assert_eq!(t.size(Tree::ROOT), 50);
        assert_eq!(t.ids().count(), 2);
    }
}
