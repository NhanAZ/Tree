//! Coalesce Windows notifications by parent. Re-read only touched directories
//! and new subtrees. Build a complete replacement off the UI thread, so readers
//! never see half a rename or totals from different generations.
use super::*;
use crate::scan::{self, Progress};
use anyhow::{Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

struct Entry {
    name: String,
    bytes: u64,
    dir: bool,
    keep: Option<Id>,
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
        let mut changes = HashMap::new();
        for parent in parents {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            let path = self.path(parent);
            let Ok(_guard) = crate::delete::pin_dir(&path) else {
                continue;
            };
            let Ok(entries) = fs::read_dir(&path) else {
                continue;
            };
            let old: HashMap<_, _> = self
                .children(parent)
                .iter()
                .map(|&id| (self.name(id), id))
                .collect();
            let mut replacement = Vec::new();
            let mut different = false;
            for item in entries {
                let entry = item?;
                let meta = entry.metadata()?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if scan::reparse(&meta) || !scan::valid_name(&name) {
                    continue;
                }
                let dir = meta.is_dir();
                let keep = old.get(name.as_str()).copied().filter(|&id| {
                    let n = self.node(id);
                    n.dir == dir
                        && (dir || n.bytes == meta.len())
                        && !(dir && replaced.contains(&entry.path()))
                });
                different |= keep.is_none();
                replacement.push(Entry {
                    name,
                    bytes: meta.len(),
                    dir,
                    keep,
                });
            }
            if different || old.len() != replacement.len() {
                changes.insert(parent, replacement);
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let mut next = Self::new(self.root.clone());
        next.skipped = self.skipped;
        next.reserve_snapshot(self.capacity_hint());
        let mut stack = vec![(0, 0)];
        let mut added = Vec::new();
        while let Some((old, new)) = stack.pop() {
            ensure!(!progress.cancel.load(Relaxed), "Cancelled");
            if let Some(items) = changes.remove(&old) {
                for item in items {
                    let id = next.add(new, &item.name, item.dir, item.bytes);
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
            let Ok(branch) = scan::walk(path, progress, (0, 0)) else {
                next.skipped += 1;
                continue;
            };
            next.skipped += branch.skipped;
            let base = next.nodes.len() as Id - 1;
            for (i, node) in branch.nodes.iter().enumerate().skip(1) {
                next.add(
                    if node.parent == 0 {
                        id
                    } else {
                        base + node.parent
                    },
                    branch.name(i as Id),
                    node.dir,
                    node.bytes,
                );
            }
        }
        ensure!(!progress.cancel.load(Relaxed), "Cancelled");
        next.finish();
        Ok(Some(next))
    }
}

#[test]
fn changes_match_rescan() -> Result<()> {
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
