//! Coalesce Windows notifications by parent. Re-read only touched directories
//! and new subtrees. Build a complete replacement off the UI thread, so readers
//! never see half a rename or totals from different generations.
use super::*;
use crate::scan::{self, Progress};
use anyhow::{Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

struct Entry {
    name: String,
    bytes: u64,
    dir: bool,
    keep: Option<Id>,
    frn: u64,
}

impl Index {
    pub fn find_path(&self, path: &Path) -> Option<Id> {
        let mut id = 0;
        for part in path.strip_prefix(&self.root).ok()?.iter() {
            let name = part.to_str()?;
            id = *self
                .children(id)
                .iter()
                .find(|&&child| self.name(child) == name)?;
        }
        Some(id)
    }

    pub fn refresh(
        &self,
        paths: &HashSet<PathBuf>,
        replaced: &HashSet<PathBuf>,
        progress: &Progress,
    ) -> Result<Option<Index>> {
        let mut parents = HashSet::new();
        for path in paths {
            let mut dir = path.parent();
            while let Some(p) = dir {
                if let Some(id) = self.find_path(p)
                    && self.node(id).dir
                {
                    parents.insert(id);
                    break;
                }
                dir = p.parent();
            }
        }
        self.refresh_parents(parents, replaced, &HashSet::new(), progress)
    }

    pub fn reconcile(
        &self,
        delta: &crate::journal::Delta,
        progress: &Progress,
    ) -> Result<Option<Index>> {
        let mut parents = HashSet::new();
        let mut seen = HashSet::new();
        let mut aliases = HashSet::new();
        // Include every known hard link, plus the old and new parents of
        // moves. Newly created branches are walked once below.
        for (id, node) in self.nodes.iter().enumerate() {
            if id.is_multiple_of(16384) {
                ensure!(!progress.cancel.load(Relaxed), "Cancelled")
            }
            if id != 0 && node.len == 0 {
                continue;
            }
            if node.dir && delta.parents.contains(&node.frn) {
                parents.insert(id as Id);
            }
            if id != 0 && delta.files.contains(&node.frn) {
                if !node.dir && !seen.insert(node.frn) {
                    aliases.insert(node.frn);
                }
                parents.insert(node.parent);
            }
        }
        ensure!(parents.len() <= 50_000, "Many directories changed");
        self.refresh_parents(parents, &HashSet::new(), &aliases, progress)
    }

    fn refresh_parents(
        &self,
        parents: HashSet<Id>,
        replaced: &HashSet<PathBuf>,
        aliases: &HashSet<u64>,
        progress: &Progress,
    ) -> Result<Option<Index>> {
        let mut sizes = HashMap::new();
        let mut changes = HashMap::new();
        let mut buffered = 0usize;
        for parent in parents {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            let path = self.path(parent);
            let entries = match scan::entries::read(&path, progress) {
                Ok((entries, _)) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && parent != 0 => continue,
                Err(e)
                    if e.kind() == std::io::ErrorKind::PermissionDenied
                        && self.children(parent).is_empty() =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let old: HashMap<_, _> = self
                .children(parent)
                .iter()
                .map(|&id| (self.name(id), id))
                .collect();
            let mut replacement = Vec::new();
            let mut different = false;
            for entry in entries {
                let scan::entries::Entry {
                    name,
                    size,
                    dir,
                    frn,
                } = entry;
                // NTFS directory entries for other links can still report the
                // old length. Query the file once and use it for every alias.
                let size = if !dir && aliases.contains(&frn) {
                    match sizes.entry(frn) {
                        std::collections::hash_map::Entry::Occupied(v) => *v.get(),
                        std::collections::hash_map::Entry::Vacant(v) => {
                            let size = scan::entries::file_size(&path.join(&name), frn)?;
                            v.insert(size);
                            size
                        }
                    }
                } else {
                    size
                };
                let keep = old.get(name.as_str()).copied().filter(|&id| {
                    let n = self.node(id);
                    n.dir == dir
                        && n.frn == frn
                        && (dir || n.bytes == size)
                        && !(dir && replaced.contains(&path.join(&name)))
                });
                different |= keep.is_none();
                replacement.push(Entry {
                    name,
                    bytes: size,
                    frn,
                    dir,
                    keep,
                });
            }
            if different || old.len() != replacement.len() {
                buffered += replacement.len();
                ensure!(
                    buffered <= 1_000_000 && scan::headroom(128 << 20),
                    scan::LIMIT
                );
                changes.insert(parent, replacement);
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let (count, names) = self.capacity_hint();
        ensure!(scan::headroom(count * 80 + names), scan::LIMIT);
        let mut next = Self::new(self.root.clone());
        next.set_reference(0, self.node(0).frn);
        next.cursor = self.cursor;
        next.skipped = self.skipped;
        next.reserve_snapshot(self.capacity_hint());
        let mut stack = vec![(0, 0)];
        let mut added = Vec::new();
        while let Some((old, new)) = stack.pop() {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            let count = changes
                .get(&old)
                .map_or_else(|| self.children(old).len(), Vec::len);
            ensure!(
                next.nodes.len() + count <= scan::MAX_ITEMS + 1 && next.names.len() <= 384 << 20,
                scan::LIMIT
            );
            if let Some(items) = changes.remove(&old) {
                for item in items {
                    let id = next.add(new, &item.name, item.dir, item.bytes);
                    next.set_reference(id, item.frn);
                    if item.dir {
                        if let Some(prev) = item.keep {
                            stack.push((prev, id));
                        } else {
                            added.push(id);
                        }
                    }
                }
            } else {
                for &child in self.children(old) {
                    let n = self.node(child);
                    let id = next.add(new, self.name(child), n.dir, n.bytes);
                    next.set_reference(id, n.frn);
                    if n.dir && (n.count != 0 || changes.contains_key(&child)) {
                        stack.push((child, id));
                    }
                }
            }
        }
        for id in added {
            let path = next.path(id);
            let Ok(_guard) = crate::delete::pin_dir(&path) else {
                next.skipped += 1;
                continue;
            };
            let branch = scan::walk(path, progress, (0, 0))?;
            ensure!(
                next.nodes.len() + branch.nodes.len() <= scan::MAX_ITEMS + 2
                    && next.names.len() + branch.names.len() <= 384 << 20
                    && scan::headroom(branch.nodes.len() * 80 + branch.names.len()),
                scan::LIMIT
            );
            next.skipped += branch.skipped;
            let base = next.nodes.len() as Id - 1;
            for (i, node) in branch.nodes.iter().enumerate().skip(1) {
                let id = next.add(
                    if node.parent == 0 {
                        id
                    } else {
                        base + node.parent
                    },
                    branch.name(i as Id),
                    node.dir,
                    node.bytes,
                );
                next.set_reference(id, node.frn);
            }
        }
        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
        if !next.has_references() {
            next.cursor = None
        }
        next.finish();
        Ok(Some(next))
    }
}

#[test]
fn changes_match_rescan() -> Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let p = Progress::default();
    let r = dir.path();
    fs::create_dir(r.join("one"))?;
    fs::write(r.join("first"), "one")?;
    fs::write(r.join("one/sub"), "two")?;
    let tree = scan::scan(r.into(), &p)?;
    fs::rename(r.join("first"), r.join("new"))?;
    fs::remove_file(r.join("one/sub"))?;
    fs::create_dir(r.join("one/nested"))?;
    fs::write(r.join("one/nested/ảnh"), "abcdef")?;
    let paths = HashSet::from([r.join("first"), r.join("one/sub"), r.join("one/nested")]);
    let next = tree.refresh(&paths, &paths, &p)?.unwrap();
    assert_eq!(next.node(0).bytes, 9);
    assert_eq!(next.node(0).files, 2);
    assert!(next.find_path(&r.join("one/nested/ảnh")).is_some());
    assert!(next.find_path(&r.join("first")).is_none());
    fs::write(r.join("new"), "x")?;
    let changed = HashSet::from([r.join("new")]);
    let updated = next.refresh(&changed, &changed, &p)?.unwrap();
    assert_eq!(updated.node(0).bytes, 7);
    assert!(updated.refresh(&changed, &changed, &p)?.is_none());
    Ok(())
}
