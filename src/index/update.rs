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

struct ChangedDir {
    entries: scan::entries::Entries,
    keeps: Vec<Option<Id>>,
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
        // Resolve shared parents once, memoizing ancestor directories so wide
        // fan-outs don't repeat linear child scans across the same directory.
        let mut parents = HashSet::new();
        let mut visited = HashSet::new();
        let mut resolved: HashMap<&Path, (Id, bool)> = HashMap::new();
        resolved.insert(&self.root, (0, true));
        let mut remaining = 16_000_000usize;
        let mut pending_parts = Vec::new();
        for path in paths {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            if let Some(p) = path.parent() {
                if !visited.insert(p) {
                    continue;
                }
                if let Some(&(id, _)) = resolved.get(p) {
                    parents.insert(id);
                    continue;
                }
                let _ = p.strip_prefix(&self.root)?;
                pending_parts.clear();
                let mut cur = p;
                let (mut id, mut exact) = loop {
                    if let Some(&found) = resolved.get(cur) {
                        break found;
                    }
                    pending_parts.push(cur);
                    let Some(up) = cur.parent() else {
                        break (0, true);
                    };
                    cur = up;
                };
                if exact {
                    for anc in pending_parts.drain(..).rev() {
                        let Some(part) = anc.file_name() else {
                            continue;
                        };
                        let children = self.children(id);
                        remaining = remaining.checked_sub(children.len() + 1).ok_or_else(|| {
                            anyhow::anyhow!("Notification lookup budget exceeded")
                        })?;
                        let Some(&child) = children.iter().find(|&&c| part == self.name(c)) else {
                            resolved.insert(anc, (id, false));
                            exact = false;
                            break;
                        };
                        if !self.node(child).dir {
                            resolved.insert(anc, (id, false));
                            exact = false;
                            break;
                        }
                        id = child;
                        resolved.insert(anc, (id, true));
                    }
                }
                resolved.entry(p).or_insert((id, exact));
                parents.insert(id);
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
        if delta.parents.is_empty() && delta.files.is_empty() {
            return Ok(None);
        }
        let mut bloom = [0u64; 1024];
        let use_bloom = delta.parents.len() + delta.files.len() <= 16_384;
        if use_bloom {
            for &frn in delta.parents.iter().chain(delta.files.iter()) {
                let h = frn.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 48;
                bloom[(h as usize) >> 6] |= 1u64 << (h & 63);
            }
        }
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
            if use_bloom {
                let h = node.frn.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 48;
                if (bloom[(h as usize) >> 6] >> (h & 63)) & 1 == 0 {
                    continue;
                }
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
            ensure!(parents.len() <= 50_000, "Many directories changed");
        }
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
        let mut changes: HashMap<Id, ChangedDir> = HashMap::new();
        let mut buffered = 0usize;
        let mut buffered_bytes = 0usize;
        let mut examined = 0usize;
        let parent_list: Vec<Id> = parents.into_iter().collect();
        // Bound completed reads held by collect(), separately from changes
        // retained until the replacement index is assembled.
        const IN_FLIGHT: usize = (128 << 20) / scan::entries::DIRECTORY_BYTES;
        for chunk in parent_list.chunks(IN_FLIGHT) {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            let paths: Vec<PathBuf> = chunk.iter().map(|&id| self.path(id)).collect();
            ensure!(
                scan::headroom(paths.len() * scan::entries::DIRECTORY_BYTES),
                cache::MemoryLimit
            );
            let reads = if paths.len() >= 2 {
                scan::read_many(&paths, progress)?
            } else {
                paths
                    .iter()
                    .map(|path| scan::entries::read(path, progress))
                    .collect()
            };
            for ((&parent, path), read_result) in chunk.iter().zip(paths).zip(reads) {
                ensure!(!progress.cancel.load(Relaxed), "Cancelled");
                let mut entries = match read_result {
                    Ok(entries) => entries,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && parent != 0 => continue,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::PermissionDenied
                            && self.children(parent).is_empty() =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                ensure!(scan::headroom(128 << 20), cache::MemoryLimit);
                examined += entries.items.len();
                ensure!(examined <= scan::MAX_ITEMS, "Too many entries to refresh");
                let old: HashMap<_, _> = self
                    .children(parent)
                    .iter()
                    .map(|&id| (self.name(id), id))
                    .collect();
                let mut keeps = Vec::new();
                keeps
                    .try_reserve_exact(entries.items.len())
                    .map_err(|_| cache::MemoryLimit)?;
                let mut different = false;
                let mut offset = 0usize;
                for (i, entry) in entries.items.iter_mut().enumerate() {
                    if i.is_multiple_of(4096) {
                        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
                    }
                    let name = &entries.names[offset..offset + entry.len as usize];
                    offset += entry.len as usize;
                    // NTFS directory entries for other links can still report the
                    // old length. Query the file once and use it for every alias.
                    if !entry.dir && aliases.contains(&entry.frn) {
                        entry.size = match sizes.entry(entry.frn) {
                            std::collections::hash_map::Entry::Occupied(v) => *v.get(),
                            std::collections::hash_map::Entry::Vacant(v) => {
                                let size = scan::entries::file_size(&path.join(name), entry.frn)?;
                                v.insert(size);
                                size
                            }
                        };
                    }
                    let keep = old.get(name).copied().filter(|&id| {
                        let n = self.node(id);
                        n.dir == entry.dir
                            && n.frn == entry.frn
                            && (entry.dir || n.bytes == entry.size)
                            && !(entry.dir
                                && !replaced.is_empty()
                                && replaced.contains(&path.join(name)))
                    });
                    different |= keep.is_none();
                    keeps.push(keep);
                }
                if different || old.len() != entries.items.len() {
                    buffered += entries.items.len();
                    buffered_bytes += entries.items.capacity() * size_of::<scan::entries::Entry>()
                        + entries.names.capacity()
                        + keeps.capacity() * size_of::<Option<Id>>();
                    ensure!(
                        buffered <= 1_000_000
                            && buffered_bytes <= 128 << 20
                            && scan::headroom(128 << 20),
                        cache::MemoryLimit
                    );
                    changes.insert(parent, ChangedDir { entries, keeps });
                }
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let (count, names) = self.capacity_hint();
        ensure!(scan::headroom(count * 80 + names), cache::MemoryLimit);
        let mut next = Self::new(self.root.clone());
        next.set_reference(0, self.node(0).frn);
        next.cursor = self.cursor;
        next.skipped = self.skipped;
        next.reserve_snapshot(self.capacity_hint())?;
        let mut stack = vec![(0, 0)];
        let mut added = Vec::new();
        while let Some((old, new)) = stack.pop() {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            if let Some(changed) = changes.remove(&old) {
                next.reserve_batch(changed.entries.items.len(), changed.entries.names.len())?;
                let first = next.add_batch(new, &changed.entries);
                for (i, (item, keep)) in changed.entries.items.iter().zip(changed.keeps).enumerate()
                {
                    if i.is_multiple_of(4096) {
                        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
                    }
                    if item.dir {
                        let id = first + i as Id;
                        if let Some(prev) = keep {
                            stack.push((prev, id));
                        } else {
                            added.push(id);
                        }
                    }
                }
            } else {
                let children = self.children(old);
                next.reserve_batch(
                    children.len(),
                    children.iter().map(|&id| self.node(id).len as usize).sum(),
                )?;
                for (i, &child) in children.iter().enumerate() {
                    if i.is_multiple_of(4096) {
                        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
                    }
                    let n = self.node(child);
                    let id = next.add_with_ref(new, self.name(child), n.dir, n.bytes, n.frn);
                    if n.dir && (n.count != 0 || changes.contains_key(&child)) {
                        stack.push((child, id));
                    }
                }
            }
        }
        for id in added {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            let path = next.path(id);
            let _guard = crate::delete::pin_dir(&path)?;
            // Append directly so a large new subtree is never stored twice.
            next = scan::extend(next, id, path, progress)?;
        }
        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
        if !next.has_references() {
            next.cursor = None
        }
        next.finish_checked(&progress.cancel)?;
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

#[test]
fn repeated_branch_replacement_matches_fresh_walk() -> Result<()> {
    use std::{fs, sync::Arc};
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut current = Arc::new(scan::scan(root.into(), &Progress::default())?);
    for i in 1..=24 {
        let branch = root.join(format!("branch-{i}"));
        let mut paths = HashSet::from([branch.clone()]);
        if i > 1 {
            let previous = root.join(format!("branch-{}", i - 1));
            fs::rename(&previous, &branch)?;
            paths.insert(previous);
        }
        let nested = branch.join("one/two");
        fs::create_dir_all(&nested)?;
        fs::write(nested.join("file"), vec![1; i])?;
        fs::create_dir_all(branch.join(format!("other-{i}")))?;
        let cancelled = Progress::default();
        cancelled.cancel.store(true, Relaxed);
        assert!(current.refresh(&paths, &paths, &cancelled).is_err());
        let prior = Arc::downgrade(&current);
        current = Arc::new(
            current
                .refresh(&paths, &paths, &Progress::default())?
                .unwrap(),
        );
        assert!(prior.upgrade().is_none());
        let expected = scan::scan(root.into(), &Progress::default())?;
        assert_eq!(current.node(0).bytes, i as u64);
        assert_eq!(current.capacity_hint(), expected.capacity_hint());
        for id in 0..expected.next_id() {
            let actual = current.find_path(&expected.path(id)).unwrap();
            assert_eq!(current.node(actual).bytes, expected.node(id).bytes);
        }
    }
    Ok(())
}

#[test]
fn refresh_memoizes_wide_ancestors_across_many_subfolders() -> Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let wide = root.join("wide");
    fs::create_dir(&wide)?;
    for i in 0..200 {
        let sub = wide.join(format!("sub-{i}"));
        fs::create_dir(&sub)?;
        fs::write(sub.join("a"), b"x")?;
    }
    let p = Progress::default();
    let tree = scan::scan(root.into(), &p)?;
    let mut changed = HashSet::new();
    for i in 0..200 {
        let f = wide.join(format!("sub-{i}")).join("a");
        fs::write(&f, b"updated")?;
        changed.insert(f);
    }
    let updated = tree.refresh(&changed, &HashSet::new(), &p)?.unwrap();
    assert_eq!(updated.node(0).bytes, 200 * 7);
    assert_eq!(updated.node(0).files, 200);

    // Ensure a missing branch doesn't misresolve a sibling with the same leaf name.
    fs::create_dir_all(wide.join("other"))?;
    fs::write(wide.join("other/keep"), b"abc")?;
    let with_other = scan::scan(root.into(), &p)?;
    fs::create_dir_all(wide.join("missing/deep/other"))?;
    fs::write(wide.join("missing/deep/other/added"), b"xyz")?;
    let missing_paths = HashSet::from([
        wide.join("missing/deep/file"),
        wide.join("missing/deep/other/added"),
    ]);
    let after_missing = with_other
        .refresh(&missing_paths, &HashSet::new(), &p)?
        .unwrap();
    assert_eq!(after_missing.node(0).bytes, 200 * 7 + 6);
    assert!(
        after_missing
            .find_path(&wide.join("missing/deep/other/added"))
            .is_some()
    );
    assert!(after_missing.find_path(&wide.join("other/keep")).is_some());
    Ok(())
}
