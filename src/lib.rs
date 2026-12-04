//! The engine of Diskobra. It has no user interface code.

pub mod apps;
pub mod cleanup;
pub mod duplicates;
pub mod i18n;
pub mod icon;
pub mod log;
pub mod remote;
pub mod remove;
pub mod scan;
pub mod tree;
pub mod volumes;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};

pub use tree::{Item, NodeId, Tree};

/// The disk or directory that the user selected.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Local(PathBuf),
    Remote(remote::Host, PathBuf),
}

/// A task thread writes these values. The user interface reads them.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    /// Directories or files that the system did not let the task read.
    pub denied: AtomicU64,
    /// The user interface sets this value to stop the task.
    pub cancel: AtomicBool,
}

/// True if a cloud service keeps this file the same on all the devices of the user. A removal also removes it there.
pub fn is_synced(path: &Path) -> bool {
    let parts: Vec<_> = path.components().map(|c| c.as_os_str()).collect();
    parts.windows(2).any(|p| p[0] == "Library" && (p[1] == "Mobile Documents" || p[1] == "CloudStorage"))
}

/// Nodes that the user can remove together.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: String,
    /// What the nodes are, and what occurs after the removal.
    pub note: String,
    /// False: the user must examine and select each node manually.
    pub certain: bool,
    pub nodes: Vec<NodeId>,
}

impl Source {
    pub fn scan(&self, progress: &Progress) -> io::Result<Tree> {
        match self {
            Self::Local(root) => scan::scan(root, progress),
            Self::Remote(host, root) => remote::scan(host, root, progress),
        }
    }

    /// Tells if a removal of this path is permanent or goes to the Trash.
    pub fn removal(&self, path: &Path) -> remove::Removal {
        match self {
            Self::Local(_) => remove::removal(path),
            Self::Remote(..) => remove::Removal::Permanent,
        }
    }

    /// Removes one item. `confirmed` is the removal type that the user accepted.
    pub fn remove(&self, item: &Item, confirmed: remove::Removal) -> io::Result<()> {
        match self {
            Self::Local(root) => remove::remove(root, item, confirmed),
            Self::Remote(host, root) => remote::remove(host, root, item, confirmed),
        }
    }

    /// Tells if the item is still as the scan found it. An SSH host cannot answer this.
    pub fn is_unchanged(&self, item: &Item) -> bool {
        match self {
            Self::Local(root) => remove::is_unchanged(root, item),
            Self::Remote(..) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn knows_the_directories_of_cloud_services() {
        let is_synced = |path: &str| super::is_synced(path.as_ref());
        assert!(is_synced("/Users/a/Library/Mobile Documents/com~apple~CloudDocs/b"));
        assert!(is_synced("/Users/a/Library/CloudStorage/Dropbox/b"));
        assert!(!is_synced("/Users/a/Documents/Mobile Documents"));
    }
}
