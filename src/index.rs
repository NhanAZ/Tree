use rayon::prelude::*;
pub mod cache;
mod update;
use std::{
    cmp::Ordering,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

pub type Id = u32;

#[derive(Clone, Default)]
pub struct Node {
    pub bytes: u64,
    pub frn: u64,
    pub files: u32,
    pub folders: u32,
    pub parent: Id,
    first: Id,
    count: u32,
    start: usize,
    len: u16,
    pub dir: bool,
}

#[derive(Clone, Default)]
pub struct Index {
    pub root: PathBuf,
    nodes: Vec<Node>,
    names: String,
    order: Vec<Id>,
    ranked: Vec<Id>,
    pub skipped: u64,
    pub mft: bool,
    pub cursor: Option<crate::journal::Cursor>,
}

impl Index {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            nodes: vec![Node {
                dir: true,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    // The MFT already tells us how many names it contains. Avoid growing
    // a multi-million-entry arena while the raw scan is still resident.
    pub fn reserve_entries(&mut self, count: usize) {
        self.nodes.reserve_exact(count);
        self.names.reserve_exact(count.saturating_mul(24));
    }

    pub fn capacity_hint(&self) -> (usize, usize) {
        (self.nodes.len().saturating_sub(1), self.names.len())
    }

    pub fn next_id(&self) -> Id {
        Id::try_from(self.nodes.len()).expect("Too many entries")
    }

    pub fn reserve_snapshot(&mut self, (entries, names): (usize, usize)) {
        // Leave a little headroom for changes since the previous scan.
        self.nodes.reserve_exact(entries + entries / 20);
        self.names.reserve_exact(names + names / 20);
    }

    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn name(&self, id: Id) -> &str {
        let n = self.node(id);
        &self.names[n.start..n.start + n.len as usize]
    }

    pub fn path(&self, mut id: Id) -> PathBuf {
        let mut parts = Vec::new();
        while id != 0 {
            parts.push(self.name(id));
            id = self.node(id).parent;
        }
        let mut path = self.root.clone();
        path.extend(parts.into_iter().rev());
        path
    }

    pub fn children(&self, id: Id) -> &[Id] {
        let n = self.node(id);
        &self.order[n.first as usize..(n.first + n.count) as usize]
    }

    // Each directory is appended as one contiguous batch. Parents always precede children.
    pub fn add(&mut self, parent: Id, name: &str, dir: bool, bytes: u64) -> Id {
        let id = self.next_id();
        let p = &mut self.nodes[parent as usize];
        if p.count == 0 {
            p.first = id;
        }
        debug_assert_eq!(p.first + p.count, id);
        p.count += 1;
        self.nodes.push(Node {
            bytes: if dir { 0 } else { bytes },
            parent,
            dir,
            start: self.names.len(),
            len: name.len() as u16,
            ..Default::default()
        });
        self.names.push_str(name);
        id
    }

    pub fn has_references(&self) -> bool {
        self.nodes.iter().all(|n| n.frn != 0)
    }

    pub fn set_reference(&mut self, id: Id, frn: u64) {
        self.nodes[id as usize].frn = frn;
    }

    pub fn finish(&mut self) {
        for id in (1..self.nodes.len()).rev() {
            let (before, current) = self.nodes.split_at_mut(id);
            let n = &current[0];
            let p = &mut before[n.parent as usize];
            p.bytes = p.bytes.saturating_add(n.bytes);
            p.files += n.files + u32::from(!n.dir);
            p.folders += n.folders + u32::from(n.dir);
        }
        // Both sorts only read nodes and can run concurrently.
        (self.order, self.ranked) = rayon::join(
            || {
                let mut order: Vec<_> = (0..self.nodes.len() as Id).collect();
                self.sort_children(&mut order[1..]);
                order
            },
            || {
                // Sort contiguous keys instead of repeatedly chasing IDs
                // across the full node arena. The largest bucket includes
                // all sizes that need more than 32 bits.
                let mut keys: Vec<_> = (1..self.nodes.len() as Id)
                    .map(|id| {
                        let size = self.node(id).bytes.min(u32::MAX as u64);
                        ((u32::MAX as u64 - size) << 32) | id as u64
                    })
                    .collect();
                keys.par_sort_unstable();
                let large = keys.partition_point(|&key| key <= u32::MAX as u64);
                let mut ranked: Vec<Id> = keys.into_iter().map(|key| key as Id).collect();
                ranked[..large].par_sort_unstable_by_key(|&id| self.rank_key(id));
                ranked
            },
        );
    }

    // Each sibling group occupies one contiguous, unsorted ID range.
    // Split only at group boundaries so workers have disjoint outputs.
    fn sort_children(&self, mut ids: &mut [Id]) {
        if ids.len() >= 32_768 {
            let mid = ids[ids.len() / 2];
            let group = self.node(self.node(mid).parent);
            let split = if group.first == ids[0] {
                group.first + group.count
            } else {
                group.first
            };
            let cut = (split - ids[0]) as usize;
            if cut < ids.len() {
                let (left, right) = ids.split_at_mut(cut);
                rayon::join(|| self.sort_children(left), || self.sort_children(right));
                return;
            }
        }
        while let Some(&id) = ids.first() {
            let count = self.node(self.node(id).parent).count as usize;
            let (group, rest) = ids.split_at_mut(count);
            if count >= 32_768 {
                group.par_sort_unstable_by(|&a, &b| self.compare(a, b));
            } else {
                group.sort_unstable_by(|&a, &b| self.compare(a, b));
            }
            ids = rest;
        }
    }

    fn rank_key(&self, id: Id) -> (std::cmp::Reverse<u64>, Id) {
        (std::cmp::Reverse(self.node(id).bytes), id)
    }

    // IDs stay stable so open folders remain open. Removed entries have no name
    // and are unreachable through either the parent ranges or search.
    pub fn detach(&mut self, id: Id) {
        assert_ne!(id, 0);
        let removed = self.node(id);
        let bytes = removed.bytes;
        let files = removed.files + u32::from(!removed.dir);
        let folders = removed.folders + u32::from(removed.dir);
        let mut child = id;
        while child != 0 {
            let parent = self.node(child).parent;
            let at = self
                .children(parent)
                .iter()
                .position(|&x| x == child)
                .unwrap();
            let old_rank = if parent != 0 {
                self.ranked
                    .binary_search_by_key(&self.rank_key(parent), |&other| self.rank_key(other))
                    .ok()
            } else {
                None
            };
            let n = &mut self.nodes[parent as usize];
            n.bytes = n.bytes.saturating_sub(bytes);
            n.files -= files;
            n.folders -= folders;
            let start = n.first as usize;
            let end = start + n.count as usize;
            if child == id {
                self.order[start + at..end].rotate_left(1);
                n.count -= 1;
            } else {
                // A shrinking directory can only move down the size ranking.
                let shift = self.order[start + at + 1..end]
                    .partition_point(|&other| self.compare(other, child).is_lt());
                self.order[start + at..=start + at + shift].rotate_left(1);
            }
            if let Some(old) = old_rank {
                let shift = self.ranked[old + 1..]
                    .partition_point(|&other| self.rank_key(other) < self.rank_key(parent));
                self.ranked[old..=old + shift].rotate_left(1);
            }
            child = parent;
        }
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            todo.extend_from_slice(self.children(id));
            let n = &mut self.nodes[id as usize];
            n.len = 0;
            n.count = 0;
        }
    }

    fn compare(&self, a: Id, b: Id) -> Ordering {
        self.node(b)
            .bytes
            .cmp(&self.node(a).bytes)
            .then_with(|| self.name(a).cmp(self.name(b)))
            .then(a.cmp(&b))
    }

    // Walk the existing ranking, skipping directories and detached entries.
    pub fn largest_files(&self, text: &str, cancel: &AtomicBool) -> Vec<Id> {
        let needle = text.to_lowercase();
        self.ranked
            .iter()
            .copied()
            .take_while(|_| !cancel.load(Relaxed))
            .filter(|&id| {
                !self.node(id).dir
                    && !self.name(id).is_empty()
                    && (needle.is_empty() || self.matches(id, &needle))
            })
            .take(100)
            .collect()
    }

    fn matches(&self, id: Id, needle: &str) -> bool {
        let name = self.name(id);
        if name.is_ascii() {
            name.as_bytes()
                .windows(needle.len())
                .any(|s| s.eq_ignore_ascii_case(needle.as_bytes()))
        } else {
            name.to_lowercase().contains(needle)
        }
    }

    pub fn search(&self, text: &str, cancel: &AtomicBool) -> Vec<Id> {
        let needle = text.to_lowercase();
        if needle.is_empty() {
            return vec![];
        }
        let matched: Vec<bool> = (0..self.nodes.len() as Id)
            .into_par_iter()
            .with_min_len(4096)
            .map(|id| {
                if cancel.load(Relaxed) {
                    return false;
                }
                self.matches(id, &needle)
            })
            .collect();
        if cancel.load(Relaxed) {
            return Vec::new();
        }
        self.ranked
            .par_iter()
            .copied()
            .filter(|&id| matched[id as usize])
            .collect()
    }
}

pub fn bytes(n: u64) -> String {
    let mut size = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB", "EB"] {
        if size < 1024.0 {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{size:.2} {unit}")
            };
        }
        size /= 1024.0;
    }
    unreachable!()
}

pub fn count(n: u64) -> String {
    let text = n.to_string();
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i > 0 && (text.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_orders_match_full_width_reference() {
        let mut tree = Index::new("T:\\".into());
        let folders: Vec<_> = (0..1500)
            .map(|i| tree.add(0, &format!("folder{i}"), true, 0))
            .collect();
        for &parent in folders.iter().rev() {
            let count = if parent == 600 { 40_000 } else { 31 };
            for i in 0..count {
                let size = match i % 7 {
                    0 => u32::MAX as u64,
                    1 => u32::MAX as u64 + 1,
                    2 => 1 << 36,
                    _ => i % 13,
                };
                tree.add(parent, &format!("{i}"), false, size);
            }
        }
        tree.finish();
        let mut expected: Vec<_> = (1..tree.next_id()).collect();
        expected.sort_unstable_by_key(|&id| tree.rank_key(id));
        assert_eq!(tree.ranked, expected);
        for parent in std::iter::once(0).chain(folders) {
            let node = tree.node(parent);
            let mut group: Vec<_> = (node.first..node.first + node.count).collect();
            group.sort_unstable_by(|&a, &b| tree.compare(a, b));
            assert_eq!(tree.children(parent), group);
        }
    }

    #[test]
    fn largest_files_limits_after_filtering_and_respects_cancellation() {
        let mut tree = Index::new("C:\\".into());
        for i in 0..150 {
            tree.add(0, &format!("{i}.log"), false, i);
        }
        let small = tree.add(0, "ảnh.PNG", false, 1);
        tree.finish();
        let cancel = AtomicBool::new(false);
        let top = tree.largest_files("", &cancel);
        assert_eq!(top.len(), 100);
        assert_eq!(tree.node(top[0]).bytes, 149);
        assert_eq!(tree.node(top[99]).bytes, 50);
        assert_eq!(tree.largest_files("ẢNH.png", &cancel), vec![small]);
        cancel.store(true, Relaxed);
        assert!(tree.largest_files("", &cancel).is_empty());
    }

    #[test]
    fn detach_reorders_ancestors_and_removes_nested_search_hits() {
        let mut tree = Index::new("C:\\".into());
        let a = tree.add(0, "alpha", true, 0);
        let b = tree.add(0, "beta", false, 55);
        let temp = tree.add(a, "temp", true, 0);
        let left = tree.add(a, "other", false, 9);
        let nested = tree.add(temp, "temp.txt", false, 99);
        tree.finish();
        let cancel = AtomicBool::new(false);
        assert_eq!(tree.largest_files("", &cancel), vec![nested, b, left]);
        assert_eq!(tree.largest_files(".TXT", &cancel), vec![nested]);
        assert_eq!(tree.children(0), &[a, b]);
        tree.detach(temp);
        assert_eq!(tree.largest_files("", &cancel), vec![b, left]);
        assert_eq!(tree.children(0), &[b, a]);
        assert_eq!(tree.search("a", &AtomicBool::new(false)), vec![b, a]);
        assert_eq!(tree.children(a), &[left]);
        assert_eq!(tree.node(0).bytes, 64);
        assert_eq!(tree.node(0).files, 2);
        assert_eq!(tree.node(0).folders, 1);
        assert!(tree.search("temp", &AtomicBool::new(false)).is_empty());
        tree.detach(a);
        assert_eq!(tree.node(0).bytes, 55);
        assert_eq!(tree.children(0), &[b]);
        assert!(tree.search("other", &AtomicBool::new(false)).is_empty());
    }
}
