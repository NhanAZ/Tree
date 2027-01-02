//! Read the NTFS journal through a directory handle. Windows redacts names for
//! ordinary users, so reconcile by file reference, never by journal path.
use crate::{index::Index, scan::Progress};
use anyhow::{Result, ensure};
use std::{
    collections::HashSet,
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::atomic::Ordering::Relaxed,
};
use windows_sys::Win32::{Storage::FileSystem::*, System::IO::DeviceIoControl};

use windows_sys::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL as QUERY, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL as READ_UNPRIVILEGED,
};
const MAX_IDS: usize = 500_000;
const MAX_PAGES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub journal: u64,
    pub next: i64,
}

struct Journal {
    file: std::fs::File,
    first: i64,
    end: Cursor,
}

#[derive(Default)]
pub struct Delta {
    pub parents: HashSet<u64>,
    pub files: HashSet<u64>,
}

fn io(file: &std::fs::File, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize> {
    let mut len = 0;
    // Synchronous handle. Both buffers stay live until the call returns.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            if input.is_empty() {
                std::ptr::null()
            } else {
                input.as_ptr().cast()
            },
            input.len() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    ensure!(len as usize <= out.len(), "Invalid journal reply");
    Ok(len as usize)
}

fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

impl Journal {
    fn open(root: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(root)?;
        let mut data = [0; 80];
        ensure!(
            io(&file, QUERY, &[], &mut data)? >= 56,
            "Short journal header"
        );
        let end = Cursor {
            journal: word(&data, 0),
            next: word(&data, 16) as i64,
        };
        let first = (word(&data, 8) as i64).max(word(&data, 24) as i64);
        ensure!(
            end.journal != 0 && first >= 0 && first <= end.next,
            "Invalid journal bounds"
        );
        Ok(Self { file, first, end })
    }

    fn check(&self, old: Cursor) -> Result<()> {
        ensure!(
            old.journal == self.end.journal && (self.first..=self.end.next).contains(&old.next),
            "Saved position expired or the journal changed"
        );
        Ok(())
    }

    fn read(&self, old: Cursor, p: &Progress) -> Result<Delta> {
        self.check(old)?;
        ensure!(
            crate::scan::headroom(64 << 20),
            crate::index::cache::MemoryLimit
        );
        let mut delta = Delta::default();
        let mut next = old.next;
        let mut out = vec![0; 65536];
        // READ_USN_JOURNAL_DATA_V1. All reasons, V2 records only, never wait
        // for new data. The upper bound is fixed before replay starts.
        let mut input = [0u8; 48];
        input[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        input[32..40].copy_from_slice(&old.journal.to_le_bytes());
        input[40..44].copy_from_slice(&[2, 0, 2, 0]);
        for _ in 0..MAX_PAGES {
            ensure!(!p.cancel.load(Relaxed), "Cancelled");
            if next >= self.end.next {
                return Ok(delta);
            }
            input[..8].copy_from_slice(&next.to_le_bytes());
            let n = io(&self.file, READ_UNPRIVILEGED, &input, &mut out)?;
            next = delta.page(&out[..n], next, self.end.next, p)?;
        }
        anyhow::bail!("Journal backlog too large")
    }
}

impl Delta {
    fn page(&mut self, data: &[u8], start: i64, end: i64, p: &Progress) -> Result<i64> {
        ensure!(data.len() >= 8, "Missing journal position");
        let next = word(data, 0) as i64;
        ensure!(next > start, "Journal made no progress");
        let mut records = &data[8..];
        let mut lower = start;
        while !records.is_empty() {
            ensure!(
                records.len() >= 60 && records[4..6] == [2, 0],
                "Unsupported journal record"
            );
            let n = u32::from_le_bytes(records[..4].try_into().unwrap()) as usize;
            ensure!(
                (60..=records.len()).contains(&n) && n.is_multiple_of(8),
                "Invalid journal length"
            );
            let usn = word(records, 24) as i64;
            ensure!(usn >= lower && usn < next, "Invalid journal ordering");
            if usn >= end {
                break;
            }
            lower = usn + 1;
            let file = word(records, 8);
            let parent = word(records, 16);
            ensure!(file != 0 && parent != 0, "Missing file references");
            self.parents.insert(parent);
            self.files.insert(file);
            ensure!(
                self.files.len() + self.parents.len() <= MAX_IDS,
                "Too many changed paths"
            );
            p.done.fetch_add(1, Relaxed);
            records = &records[n..];
        }
        Ok(next)
    }
}

pub fn cursor(root: &Path) -> Option<Cursor> {
    Journal::open(root).ok().map(|j| j.end)
}

pub fn replay(index: &Index, p: &Progress) -> Result<(Option<Index>, Cursor)> {
    let old = index
        .cursor
        .ok_or_else(|| anyhow::anyhow!("Missing cursor"))?;
    let journal = Journal::open(&index.root)?;
    let delta = journal.read(old, p)?;
    let mut changed = index.reconcile(&delta, p)?;
    ensure!(!p.cancel.load(Relaxed), "Cancelled");
    if let Some(next) = &mut changed
        && next.has_references()
    {
        next.cursor = Some(journal.end);
    }
    // Never advance past work not covered by the completed replay.
    Journal::open(&index.root)?.check(journal.end)?;
    Ok((changed, journal.end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{index::cache, scan};
    use std::fs;

    #[test]
    fn rejects_nonadvancing_truncated_and_unsupported_pages() {
        let mut delta = Delta::default();
        let p = Progress::default();
        let mut data = [0u8; 72];
        assert!(delta.page(&data, 1, 10, &p).is_err());
        data[..8].copy_from_slice(&10u64.to_le_bytes());
        data[8] = 64;
        data[12] = 2;
        data[16] = 1;
        data[24] = 2;
        data[32] = 3;
        assert!(delta.page(&data[..71], 1, 10, &p).is_err());
        data[12] = 3;
        assert!(delta.page(&data, 1, 10, &p).is_err());
        data[12] = 2;
        data[8] = 0;
        assert!(delta.page(&data, 1, 10, &p).is_err());
        data[8] = 64;
        assert_eq!(delta.page(&data, 1, 10, &p).unwrap(), 10);
        assert!(delta.parents.contains(&2) && delta.files.contains(&1));
    }

    #[test]
    fn rejects_reset_wrapped_and_future_cursors() -> Result<()> {
        let j = Journal {
            file: tempfile::tempfile()?,
            first: 100,
            end: Cursor {
                journal: 7,
                next: 250,
            },
        };
        for (journal, next) in [(1, 150), (7, 99), (7, 251)] {
            assert!(j.check(Cursor { journal, next }).is_err());
        }
        j.check(Cursor {
            journal: 7,
            next: 100,
        })?;
        j.check(j.end)
    }

    #[test]
    #[ignore = "requires a regular user on a local NTFS volume with a journal"]
    fn real_ntfs_reload() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("sample");
        let path = tmp.path().join("test.idx");
        let p = Progress::default();
        fs::create_dir_all(root.join("first/nested"))?;
        fs::create_dir_all(root.join("second"))?;
        fs::write(root.join("first/nested/move.txt"), "old")?;
        fs::write(root.join("first/old"), "remove")?;
        fs::write(root.join("second/keep"), "abc")?;
        fs::hard_link(root.join("second/keep"), root.join("first/link"))?;
        let initial = scan::scan(root.clone(), &p)?;
        ensure!(initial.cursor.is_some(), "Journal unavailable");
        cache::save(&initial, &path, &p.cancel)?;
        drop(initial);
        fs::rename(root.join("first/nested"), root.join("second/renamed"))?;
        fs::remove_file(root.join("first/old"))?;
        fs::write(root.join("second/keep"), "updated!")?;
        fs::create_dir_all(root.join("added/deep"))?;
        fs::write(root.join("added/deep/ảnh"), "new")?;
        let prior = cache::load(&root, &path, &p.cancel)?;
        let (updated, cursor) = replay(&prior, &p)?;
        let updated = updated.expect("replayed changed parents");
        let expected = scan::scan(root.clone(), &Progress::default())?;
        assert_eq!(updated.node(0).bytes, 22);
        assert_eq!(updated.capacity_hint(), expected.capacity_hint());
        for i in 0..expected.next_id() {
            let id = updated.find_path(&expected.path(i)).unwrap();
            if !expected.node(i).dir {
                let file = fs::File::open(expected.path(i))?;
                assert_eq!(updated.node(id).bytes, file.metadata()?.len());
            }
            assert_eq!(updated.node(id).frn, expected.node(i).frn);
        }
        assert_eq!(updated.cursor, Some(cursor));
        cache::save(&updated, &path, &p.cancel)?;
        let copy = cache::load(&root, &path, &p.cancel)?;
        assert!(replay(&copy, &p)?.0.is_none());
        p.cancel.store(true, Relaxed);
        assert!(replay(&copy, &p).is_err());
        Ok(())
    }
}
