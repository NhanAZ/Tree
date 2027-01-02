use crate::scan::{MAX_ITEMS, headroom};
use anyhow::{Result, ensure};
use cache::MemoryLimit;
use rayon::prelude::*;

const MAX_NAMES: usize = 384 << 20;

// Grow in bounded steps. An allocator may need room for both the old
// allocation and its replacement until it finishes copying.
fn target(len: usize, extra: usize, capacity: usize, limit: usize, step: usize) -> Result<usize> {
    ensure!(extra <= limit.saturating_sub(len), MemoryLimit);
    let needed = len + extra;
    if needed <= capacity {
        return Ok(capacity);
    }
    Ok(needed.max(capacity + (capacity / 4).max(step)).min(limit))
}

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
    ascii: bool,
}

const _: () = assert!(size_of::<Node>() == 48);

#[derive(Default)]
pub struct Index {
    pub root: PathBuf,
    nodes: Vec<Node>,
    names: String,
    order: Vec<Id>,
    ranked: Vec<Id>,
    pub skipped: u64,
    pub mft: bool,
    pub cursor: Option<crate::journal::Cursor>,
    unicode_fold: bool,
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

    pub fn reserve_batch(&mut self, entries: usize, names: usize) -> Result<()> {
        if entries <= self.nodes.capacity() - self.nodes.len()
            && names <= self.names.capacity() - self.names.len()
        {
            return Ok(());
        }
        let nodes = target(
            self.nodes.len(),
            entries,
            self.nodes.capacity(),
            MAX_ITEMS + 1,
            4096,
        )?;
        let bytes = target(
            self.names.len(),
            names,
            self.names.capacity(),
            MAX_NAMES,
            128 << 10,
        )?;
        if nodes > self.nodes.capacity() {
            ensure!(headroom(nodes * size_of::<Node>()), MemoryLimit);
            self.nodes
                .try_reserve_exact(nodes - self.nodes.len())
                .map_err(|_| MemoryLimit)?;
        }
        if bytes > self.names.capacity() {
            ensure!(headroom(bytes), MemoryLimit);
            self.names
                .try_reserve_exact(bytes - self.names.len())
                .map_err(|_| MemoryLimit)?;
        }
        Ok(())
    }

    pub fn preview(&self, cancel: &AtomicBool) -> Result<Self> {
        let (n, names) = self.capacity_hint();
        let peak = n * (size_of::<Node>() + 16) + names;
        ensure!(n != 0 && peak <= 128 << 20 && headroom(peak), MemoryLimit);
        ensure!(!cancel.load(Relaxed), "Cancelled");
        let mut copy = Self::new(self.root.clone());
        copy.reserve_batch(n, names)?;
        copy.nodes.clear();
        copy.nodes.extend_from_slice(&self.nodes);
        copy.names.push_str(&self.names);
        copy.skipped = self.skipped;
        copy.unicode_fold = self.unicode_fold;
        Ok(copy)
    }

    pub fn capacity_hint(&self) -> (usize, usize) {
        (self.nodes.len().saturating_sub(1), self.names.len())
    }

    pub fn next_id(&self) -> Id {
        Id::try_from(self.nodes.len()).expect("Too many entries")
    }

    pub fn reserve_snapshot(&mut self, (entries, names): (usize, usize)) -> Result<()> {
        ensure!(entries <= MAX_ITEMS && names <= MAX_NAMES, MemoryLimit);
        self.reserve_batch(
            (entries + entries / 20).min(MAX_ITEMS),
            (names + names / 20).min(MAX_NAMES),
        )
    }

    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn name(&self, id: Id) -> &str {
        let n = self.node(id);
        &self.names[n.start..n.start + n.len as usize]
    }

    pub fn path(&self, mut id: Id) -> PathBuf {
        let mut stack = [0 as Id; 32];
        let mut depth = 0usize;
        let mut extra = Vec::new();
        let mut bytes = self.root.as_os_str().len();
        while id != 0 {
            let n = self.node(id);
            bytes += 1 + n.len as usize;
            if depth < stack.len() {
                stack[depth] = id;
                depth += 1;
            } else {
                extra.push(id);
            }
            id = n.parent;
        }
        let mut path = PathBuf::with_capacity(bytes);
        path.push(&self.root);
        for &part in extra.iter().rev().chain(stack[..depth].iter().rev()) {
            path.push(self.name(part));
        }
        path
    }

    pub fn children(&self, id: Id) -> &[Id] {
        let n = self.node(id);
        &self.order[n.first as usize..(n.first + n.count) as usize]
    }

    // Each directory is appended as one contiguous batch. Parents always precede children.
    #[cfg(test)]
    pub fn add(&mut self, parent: Id, name: &str, dir: bool, bytes: u64) -> Id {
        self.add_with_ref(parent, name, dir, bytes, 0)
    }

    pub(crate) fn add_with_ref(
        &mut self,
        parent: Id,
        name: &str,
        dir: bool,
        bytes: u64,
        frn: u64,
    ) -> Id {
        let id = self.next_id();
        let p = &mut self.nodes[parent as usize];
        if p.count == 0 {
            p.first = id;
        }
        debug_assert_eq!(p.first + p.count, id);
        p.count += 1;
        let ascii = name.is_ascii();
        if !ascii && !self.unicode_fold {
            self.unicode_fold = has_ascii_fold(name);
        }
        self.nodes.push(Node {
            bytes: if dir { 0 } else { bytes },
            frn,
            parent,
            dir,
            ascii,
            start: self.names.len(),
            len: name.len() as u16,
            ..Default::default()
        });
        self.names.push_str(name);
        id
    }

    pub(crate) fn add_batch(&mut self, parent: Id, batch: &crate::scan::entries::Entries) -> Id {
        let first = self.next_id();
        let count = batch.items.len() as u32;
        if count == 0 {
            return first;
        }
        let p = &mut self.nodes[parent as usize];
        if p.count == 0 {
            p.first = first;
        }
        debug_assert_eq!(p.first + p.count, first);
        p.count += count;
        let mut offset = self.names.len();
        let batch_ascii = batch.names.is_ascii();
        if !batch_ascii && !self.unicode_fold {
            self.unicode_fold = has_ascii_fold(&batch.names);
        }
        self.names.push_str(&batch.names);
        let names_bytes = self.names.as_bytes();
        self.nodes.extend(batch.items.iter().map(|entry| {
            let start = offset;
            let len = entry.len as usize;
            offset += len;
            let ascii = batch_ascii || names_bytes[start..offset].is_ascii();
            Node {
                bytes: if entry.dir { 0 } else { entry.size },
                frn: entry.frn,
                parent,
                dir: entry.dir,
                ascii,
                start,
                len: entry.len,
                ..Default::default()
            }
        }));
        first
    }

    pub fn has_references(&self) -> bool {
        self.nodes.iter().all(|n| n.frn != 0)
    }

    pub fn set_reference(&mut self, id: Id, frn: u64) {
        self.nodes[id as usize].frn = frn;
    }

    #[cfg(test)]
    pub fn finish(&mut self) {
        self.finish_checked(&AtomicBool::new(false)).unwrap()
    }

    // A cancelled builder is discarded. Never publish partial totals.
    pub fn finish_checked(&mut self, cancel: &AtomicBool) -> Result<()> {
        let check = || {
            ensure!(!cancel.load(Relaxed), "Cancelled");
            Ok::<_, anyhow::Error>(())
        };
        check()?;
        let len = self.nodes.len();
        ensure!(headroom(len * 16), MemoryLimit);
        for id in (1..self.nodes.len()).rev() {
            if id.is_multiple_of(16384) {
                check()?;
            }
            let (before, current) = self.nodes.split_at_mut(id);
            let n = &current[0];
            let p = &mut before[n.parent as usize];
            p.bytes = p.bytes.saturating_add(n.bytes);
            p.files += n.files + u32::from(!n.dir);
            p.folders += n.folders + u32::from(n.dir);
        }
        // Both sorts only read nodes and can run concurrently.
        check()?;
        let mut order = Vec::new();
        let mut keys = Vec::new();
        let mut ranked = Vec::new();
        order.try_reserve_exact(len).map_err(|_| MemoryLimit)?;
        keys.try_reserve_exact(len - 1).map_err(|_| MemoryLimit)?;
        ranked.try_reserve_exact(len - 1).map_err(|_| MemoryLimit)?;
        rayon::join(
            || {
                order.extend(0..len as Id);
                self.sort_children(&mut order[1..], cancel);
            },
            || {
                // Sort contiguous keys instead of repeatedly chasing IDs
                // across the full node arena. The largest bucket includes
                // all sizes that need more than 32 bits.
                keys.extend((1..len as Id).map(|id| {
                    let size = self.node(id).bytes.min(u32::MAX as u64);
                    ((u32::MAX as u64 - size) << 32) | id as u64
                }));
                if cancel.load(Relaxed) {
                    return;
                }
                keys.par_sort_unstable();
                if cancel.load(Relaxed) {
                    return;
                }
                let large = keys.partition_point(|&key| key <= u32::MAX as u64);
                ranked.extend(keys.into_iter().map(|key| key as Id));
                ranked[..large].par_sort_unstable_by_key(|&id| self.rank_key(id));
            },
        );
        check()?;
        (self.order, self.ranked) = (order, ranked);
        Ok(())
    }

    // Each sibling group occupies one contiguous, unsorted ID range.
    // Split only at group boundaries so workers have disjoint outputs.
    fn sort_children(&self, mut ids: &mut [Id], cancel: &AtomicBool) {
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
                rayon::join(
                    || self.sort_children(left, cancel),
                    || self.sort_children(right, cancel),
                );
                return;
            }
        }
        let mut checked = 0usize;
        while let Some(&id) = ids.first() {
            checked += 1;
            if (checked == 1 || checked.is_multiple_of(64) || ids.len() >= 32_768)
                && cancel.load(Relaxed)
            {
                return;
            }
            let count = self.node(self.node(id).parent).count as usize;
            let (group, rest) = ids.split_at_mut(count);
            if count >= 32_768 {
                group.par_sort_unstable_by(|&a, &b| self.compare(a, b));
            } else if count == 2 {
                if self.compare(group[0], group[1]).is_gt() {
                    group.swap(0, 1);
                }
            } else if count > 2 {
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
        if cancel.load(Relaxed) {
            return Vec::new();
        }
        if needle.is_empty() {
            return self
                .ranked
                .iter()
                .copied()
                .take_while(|_| !cancel.load(Relaxed))
                .filter(|&id| !self.node(id).dir && !self.name(id).is_empty())
                .take(100)
                .collect();
        }
        let matcher = Matcher::new(needle);
        let prefix = self.ranked.len().min(65_536);
        let mut out: Vec<Id> = self.ranked[..prefix]
            .iter()
            .copied()
            .enumerate()
            .take_while(|&(i, _)| !i.is_multiple_of(1024) || !cancel.load(Relaxed))
            .filter_map(|(_, id)| {
                let n = self.node(id);
                (!n.dir
                    && n.len != 0
                    && matcher.matches(&self.names[n.start..n.start + n.len as usize], n.ascii))
                .then_some(id)
            })
            .take(100)
            .collect();
        if cancel.load(Relaxed) {
            return Vec::new();
        }
        if out.len() >= 100 || prefix == self.ranked.len() {
            return out;
        }
        for chunk in self.ranked[prefix..].chunks(262_144) {
            if cancel.load(Relaxed) {
                return Vec::new();
            }
            let hits: Vec<Id> = chunk
                .par_iter()
                .with_min_len(4096)
                .copied()
                .filter(|&id| {
                    let n = self.node(id);
                    !cancel.load(Relaxed)
                        && !n.dir
                        && n.len != 0
                        && matcher.matches(&self.names[n.start..n.start + n.len as usize], n.ascii)
                })
                .collect();
            if cancel.load(Relaxed) {
                return Vec::new();
            }
            let need = 100 - out.len();
            out.extend(hits.into_iter().take(need));
            if out.len() >= 100 {
                break;
            }
        }
        out
    }

    #[cfg(test)]
    pub fn search(&self, text: &str, cancel: &AtomicBool) -> Vec<Id> {
        self.try_search(text, cancel).unwrap()
    }

    pub fn try_search(&self, text: &str, cancel: &AtomicBool) -> Result<Vec<Id>> {
        let needle = text.to_lowercase();
        if needle.is_empty() || cancel.load(Relaxed) {
            return Ok(vec![]);
        }
        let matcher = Matcher::new(needle);
        let total = self.nodes.len().saturating_sub(1);
        if total == 0 {
            return Ok(vec![]);
        }
        let raw_swar = matcher.ascii && !self.unicode_fold;
        // Probe the first 8k nodes to gauge hit density. For typical queries
        // (< 25% match rate), sequential scan + sorting packed u64 keys is far
        // faster and still bounded; for dense queries, stream self.ranked directly.
        const PROBE: usize = 8_192;
        let probe_end = (1 + PROBE).min(self.nodes.len());
        let mut keys: Vec<u64> = Vec::new();
        let mut large = false;
        if raw_swar {
            self.scan_names_chunk(1, probe_end, &matcher, &mut keys, &mut large, cancel);
        } else {
            for id in 1..probe_end {
                if id.is_multiple_of(4096) && cancel.load(Relaxed) {
                    return Ok(Vec::new());
                }
                let n = &self.nodes[id];
                if n.len != 0
                    && matcher.matches(&self.names[n.start..n.start + n.len as usize], n.ascii)
                {
                    let bytes = n.bytes;
                    large |= bytes > u32::MAX as u64;
                    keys.push(((u32::MAX as u64 - bytes.min(u32::MAX as u64)) << 32) | id as u64);
                }
            }
        }
        if cancel.load(Relaxed) {
            return Ok(Vec::new());
        }
        if probe_end < self.nodes.len() && keys.len() * 4 >= probe_end - 1 {
            drop(keys);
            return self.search_ranked(&matcher, cancel);
        }
        for start in (probe_end..self.nodes.len()).step_by(262_144) {
            if cancel.load(Relaxed) {
                return Ok(Vec::new());
            }
            let end = (start + 262_144).min(self.nodes.len());
            let mut chunk_large = false;
            let matches: Vec<u64> = if raw_swar {
                const SUBCHUNK: usize = 16_384;
                let chunks = (end - start).div_ceil(SUBCHUNK);
                let parts: Vec<(Vec<u64>, bool)> = (0..chunks)
                    .into_par_iter()
                    .map(|i| {
                        let lo = start + i * SUBCHUNK;
                        let hi = (lo + SUBCHUNK).min(end);
                        let mut acc = Vec::new();
                        let mut big = false;
                        self.scan_names_chunk(lo, hi, &matcher, &mut acc, &mut big, cancel);
                        (acc, big)
                    })
                    .collect();
                let total_hits: usize = parts.iter().map(|(c, _)| c.len()).sum();
                let mut flat = Vec::with_capacity(total_hits);
                for (c, big) in parts {
                    chunk_large |= big;
                    flat.extend(c);
                }
                flat
            } else {
                let pairs: Vec<(u64, bool)> = (start..end)
                    .into_par_iter()
                    .with_min_len(4096)
                    .filter_map(|id| {
                        let n = &self.nodes[id];
                        if cancel.load(Relaxed) || n.len == 0 {
                            return None;
                        }
                        let name = &self.names[n.start..n.start + n.len as usize];
                        matcher.matches(name, n.ascii).then(|| {
                            let bytes = n.bytes;
                            (
                                ((u32::MAX as u64 - bytes.min(u32::MAX as u64)) << 32) | id as u64,
                                bytes > u32::MAX as u64,
                            )
                        })
                    })
                    .collect();
                let mut flat = Vec::with_capacity(pairs.len());
                for (k, big) in pairs {
                    chunk_large |= big;
                    flat.push(k);
                }
                flat
            };
            if cancel.load(Relaxed) {
                return Ok(Vec::new());
            }
            let capacity = target(keys.len(), matches.len(), keys.capacity(), MAX_ITEMS, 4096)?;
            if capacity > keys.capacity() {
                if capacity >= 65536 {
                    ensure!(headroom(capacity * size_of::<u64>()), MemoryLimit);
                }
                keys.try_reserve_exact(capacity - keys.len())
                    .map_err(|_| MemoryLimit)?;
            }
            large |= chunk_large;
            keys.extend(matches);
        }
        if cancel.load(Relaxed) {
            return Ok(Vec::new());
        }
        if keys.len() >= 4096 {
            keys.par_sort_unstable();
        } else {
            keys.sort_unstable();
        }
        if cancel.load(Relaxed) {
            return Ok(Vec::new());
        }
        let mut rows = Vec::new();
        if keys.len() >= 131_072 {
            ensure!(headroom(keys.len() * size_of::<Id>()), MemoryLimit);
        }
        rows.try_reserve_exact(keys.len())
            .map_err(|_| MemoryLimit)?;
        let big_count = if large {
            keys.partition_point(|&key| key <= u32::MAX as u64)
        } else {
            0
        };
        rows.extend(keys.into_iter().map(|k| k as Id));
        if big_count > 1 {
            rows[..big_count].par_sort_unstable_by_key(|&id| self.rank_key(id));
        }
        Ok(rows)
    }

    fn scan_names_chunk(
        &self,
        lo: usize,
        hi: usize,
        matcher: &Matcher,
        out: &mut Vec<u64>,
        large: &mut bool,
        cancel: &AtomicBool,
    ) {
        if lo >= hi {
            return;
        }
        let slice = &self.nodes[lo..hi];
        let base = slice[0].start;
        let last = &slice[slice.len() - 1];
        let end = last.start + last.len as usize;
        let hay = &self.names.as_bytes()[base..end];
        let nb = matcher.needle.as_bytes();
        let m = nb.len();
        if m > u16::MAX as usize || hay.len() < m {
            return;
        }
        let limit = hay.len() - m + 1;
        let mut pos = 0usize;
        let mut node_cursor = 0usize;
        let mut checks = 0usize;
        while let Some(hit) = matcher.find_first(hay, pos, limit) {
            checks += 1;
            if checks.is_multiple_of(4096) && cancel.load(Relaxed) {
                return;
            }
            // Don't compare across filename boundaries. In particular, a
            // long pasted query must not scan the concatenated arena at every byte.
            let abs = base + hit;
            while node_cursor + 1 < slice.len() && slice[node_cursor + 1].start <= abs {
                node_cursor += 1;
            }
            let n = &slice[node_cursor];
            let node_end = n.start + n.len as usize;
            if abs + m > node_end {
                pos = slice
                    .get(node_cursor + 1)
                    .map_or(limit, |next| next.start - base);
                continue;
            }
            if matcher.verify_at(hay, hit) {
                let bytes = n.bytes;
                *large |= bytes > u32::MAX as u64;
                out.push(
                    ((u32::MAX as u64 - bytes.min(u32::MAX as u64)) << 32)
                        | (lo + node_cursor) as u64,
                );
                pos = node_end - base;
                continue;
            }
            pos = hit + 1;
        }
    }

    fn search_ranked(&self, matcher: &Matcher, cancel: &AtomicBool) -> Result<Vec<Id>> {
        // Bound parallel scratch space to one block of the existing ranking.
        let mut rows = Vec::new();
        for chunk in self.ranked.chunks(131072) {
            if cancel.load(Relaxed) {
                return Ok(Vec::new());
            }
            let matches: Vec<_> = chunk
                .par_iter()
                .with_min_len(4096)
                .copied()
                .filter(|&id| {
                    let n = self.node(id);
                    !cancel.load(Relaxed)
                        && n.len != 0
                        && matcher.matches(&self.names[n.start..n.start + n.len as usize], n.ascii)
                })
                .collect();
            if cancel.load(Relaxed) {
                return Ok(Vec::new());
            }
            let capacity = target(rows.len(), matches.len(), rows.capacity(), MAX_ITEMS, 4096)?;
            if capacity > rows.capacity() {
                if capacity >= 131072 {
                    ensure!(headroom(capacity * size_of::<Id>()), MemoryLimit);
                }
                rows.try_reserve_exact(capacity - rows.len())
                    .map_err(|_| MemoryLimit)?;
            }
            rows.extend(matches);
        }
        Ok(rows)
    }
}

fn has_ascii_fold(s: &str) -> bool {
    s.chars()
        .any(|c| !c.is_ascii() && c.to_lowercase().any(|l| l.is_ascii()))
}

struct Matcher {
    needle: String,
    masks: [u8; 64],
    first: u8,
    first_mask: u8,
    last: u8,
    last_mask: u8,
    v_first: u64,
    v_mask: u64,
    ascii: bool,
}

impl Matcher {
    fn new(needle: String) -> Self {
        let ascii = needle.is_ascii();
        let mut masks = [0u8; 64];
        let nb = needle.as_bytes();
        let mut first = 0;
        let mut first_mask = 0;
        let mut last = 0;
        let mut last_mask = 0;
        if ascii && !nb.is_empty() {
            for (dst, &b) in masks.iter_mut().zip(nb.iter()) {
                *dst = if b.is_ascii_lowercase() { 0x20 } else { 0 };
            }
            first = nb[0];
            first_mask = masks[0];
            last = nb[nb.len() - 1];
            last_mask = if last.is_ascii_lowercase() { 0x20 } else { 0 };
        }
        Self {
            needle,
            masks,
            first,
            first_mask,
            last,
            last_mask,
            v_first: first as u64 * 0x0101_0101_0101_0101,
            v_mask: first_mask as u64 * 0x0101_0101_0101_0101,
            ascii,
        }
    }

    #[inline]
    fn find_first(&self, hay: &[u8], mut i: usize, limit: usize) -> Option<usize> {
        while i + 8 <= limit {
            let chunk = u64::from_le_bytes(hay[i..i + 8].try_into().unwrap());
            let eq = (chunk | self.v_mask) ^ self.v_first;
            let hit = eq.wrapping_sub(0x0101_0101_0101_0101) & !eq & 0x8080_8080_8080_8080;
            if hit != 0 {
                return Some(i + (hit.trailing_zeros() >> 3) as usize);
            }
            i += 8;
        }
        while i < limit {
            if (hay[i] | self.first_mask) == self.first {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    #[inline]
    fn verify_at(&self, hay: &[u8], i: usize) -> bool {
        let nb = self.needle.as_bytes();
        let m = nb.len();
        if m == 1 {
            return true;
        }
        if (hay[i + m - 1] | self.last_mask) != self.last {
            return false;
        }
        let mut j = 1;
        while j + 1 < m {
            let b = hay[i + j];
            let eq = if j < 64 {
                (b | self.masks[j]) == nb[j]
            } else {
                b.to_ascii_lowercase() == nb[j]
            };
            if !eq {
                return false;
            }
            j += 1;
        }
        true
    }

    #[inline]
    fn matches(&self, name: &str, name_ascii: bool) -> bool {
        if !self.ascii {
            return !name_ascii && name.to_lowercase().contains(&self.needle);
        }
        let nb = self.needle.as_bytes();
        let m = nb.len();
        let hay = name.as_bytes();
        if hay.len() < m {
            return false;
        }
        if !name_ascii {
            return name.to_lowercase().contains(&self.needle);
        }
        if m == 1 {
            return if self.first_mask == 0 {
                hay.contains(&self.first)
            } else {
                hay.iter().any(|&b| (b | 0x20) == self.first)
            };
        }
        let end = hay.len() - m + 1;
        let mut i = 0;
        while i < end {
            if (hay[i] | self.first_mask) == self.first
                && (hay[i + m - 1] | self.last_mask) == self.last
            {
                let mut ok = true;
                let mut j = 1;
                while j + 1 < m {
                    let b = hay[i + j];
                    let eq = if j < 64 {
                        (b | self.masks[j]) == nb[j]
                    } else {
                        b.to_ascii_lowercase() == nb[j]
                    };
                    if !eq {
                        ok = false;
                        break;
                    }
                    j += 1;
                }
                if ok {
                    return true;
                }
            }
            i += 1;
        }
        false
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

    #[test]
    fn search_handles_boundaries_unicode_folds_and_large_ranked_scans() {
        let cancel = AtomicBool::new(false);
        let mut tree = Index::new("C:\\".into());
        let a = tree.add(0, "foo", false, 10);
        let b = tree.add(0, "bar", false, 20);
        let c = tree.add(0, "ảnh.PNG", false, 5);
        let d = tree.add(
            0,
            "long-0123456789012345678901234567890123456789012345678901234567890123456789.TXT",
            false,
            30,
        );
        let mut expected_large = Vec::new();
        for i in 0..80_000u64 {
            let id = tree.add(0, &format!("item-{i:05}.dat"), false, i % 5);
            if i == 79_999 {
                expected_large.push(id);
            }
        }
        tree.finish();
        assert!(tree.search("ob", &cancel).is_empty());
        assert_eq!(tree.search(".png", &cancel), vec![c]);
        assert_eq!(tree.search("ẢNH", &cancel), vec![c]);
        assert_eq!(
            tree.search(
                "0123456789012345678901234567890123456789012345678901234567890123456789.txt",
                &cancel
            ),
            vec![d]
        );
        assert_eq!(tree.search("a", &cancel).first().copied(), Some(b));
        assert_eq!(tree.largest_files("79999.DAT", &cancel), expected_large);
        assert!(tree.search("foo", &cancel).contains(&a));
        tree.detach(a);
        assert!(tree.search("foo", &cancel).is_empty());

        let mut folded = Index::new("C:\\".into());
        let istanbul = folded.add(0, "İstanbul.log", false, 12);
        let kelvin = folded.add(0, "Kelvin.txt", false, 8);
        folded.finish();
        assert_eq!(folded.search("i", &cancel), vec![istanbul, kelvin]);
        assert_eq!(folded.search("i\u{307}stanbul", &cancel), vec![istanbul]);
        assert_eq!(folded.search("kelvin", &cancel), vec![kelvin]);
    }
}

#[test]
fn over_budget_and_cancelled_builds_stop_before_sorting() {
    let mut tree = Index::new("T:/".into());
    for (nodes, names) in [
        (MAX_ITEMS + 1, 0),
        (0, MAX_NAMES + 1),
        (usize::MAX, usize::MAX),
    ] {
        assert!(
            tree.reserve_batch(nodes, names)
                .unwrap_err()
                .is::<MemoryLimit>()
        );
    }
    assert_eq!(tree.capacity_hint(), (0, 0));
    tree.add(0, "name", false, 9);
    let cancel = AtomicBool::new(true);
    assert!(tree.finish_checked(&cancel).is_err());
    assert_eq!(tree.node(0).bytes, 0);
    assert!(tree.order.is_empty() && tree.ranked.is_empty());
    assert!(tree.search("name", &cancel).is_empty());
}

#[test]
#[ignore = "isolated large-index regression"]
fn stress_index_three_million() -> Result<()> {
    let cancel = AtomicBool::new(false);
    let mut tree = Index::new("T:/".into());
    // Match the scale of a large workstation without enumerating a disk.
    tree.reserve_batch(3_000_000, 60_000_000)?;
    for dir in 1..=3000 {
        tree.add(0, &format!("directory-{dir:04}"), true, 0);
    }
    let names: Vec<_> = (0..999).map(|n| format!("example-{n:04}.bin")).collect();
    for parent in 1..=3000 {
        for (i, name) in names.iter().enumerate() {
            tree.add(
                parent,
                name,
                false,
                (parent as u64 * 997 + i as u64) % 100_000,
            );
        }
    }
    assert_eq!(tree.capacity_hint().0, 3_000_000);
    assert!(tree.preview(&cancel).is_err());
    tree.finish_checked(&cancel)?;
    assert_eq!(tree.node(0).files, 2_997_000);
    assert_eq!(tree.node(0).folders, 3000);
    let rows = tree.search(".bin", &cancel);
    assert_eq!(rows.len(), 2_997_000);
    assert!(
        rows.windows(2)
            .all(|w| tree.node(w[0]).bytes >= tree.node(w[1]).bytes)
    );
    eprintln!(
        "3M sorted and searched, private bytes {}",
        crate::scan::private_usage().unwrap()
    );
    Ok(())
}

#[test]
fn name_search_matches_reference_after_detach() {
    let cancel = AtomicBool::new(false);
    for fold in [false, true] {
        let mut tree = Index::new("T:/".into());
        for i in 0..35_000 {
            let part = if fold && i % 7 == 0 {
                "Kelvin"
            } else if i % 17 == 0 {
                "Ảnh"
            } else {
                "abA"
            };
            tree.add(
                0,
                &format!("{part}{i:05}a"),
                false,
                (i as u64 % 41) * 1_000_000_000,
            );
        }
        tree.finish();
        for id in [1, 8192, 16385, 35000] {
            tree.detach(id);
        }
        for query in [
            "aa",
            "a",
            "ẢNH",
            "01",
            "ke",
            "aabA",
            "a".repeat(1000).as_str(),
        ] {
            let lower = query.to_lowercase();
            let expected: Vec<_> = tree
                .ranked
                .iter()
                .copied()
                .filter(|&id| tree.name(id).to_lowercase().contains(&lower))
                .collect();
            assert_eq!(tree.try_search(query, &cancel).unwrap(), expected);
            assert_eq!(
                tree.largest_files(query, &cancel),
                &expected[..expected.len().min(100)]
            );
        }
    }
}
