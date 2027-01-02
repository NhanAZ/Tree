//! Only store non-elevated snapshots on the current user's machine. Never
//! deserialize node offsets, ordering, paths or totals supplied by the cache.
use super::*;
use crate::scan::{is_drive, valid_name};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Debug)]
pub(crate) struct MemoryLimit;

impl std::fmt::Display for MemoryLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::scan::LIMIT)
    }
}
impl std::error::Error for MemoryLimit {}

const MAGIC: &[u8] = b"TREEIDX2";
const LEGACY: &[u8] = b"TREEIDX1";
const LIMIT: usize = 512 << 20;
const MAX_ENTRIES: usize = 10_000_000;

pub fn directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Tree").join("Index"))
}

pub fn location(root: &Path) -> Option<PathBuf> {
    let name = if is_drive(root) {
        format!(
            "{}.idx",
            root.as_os_str().as_encoded_bytes()[0].to_ascii_uppercase() as char
        )
    } else {
        "folder.idx".into()
    };
    Some(directory()?.join(name))
}

pub fn clear() -> Result<()> {
    if let Some(dir) = directory().filter(|d| d.exists()) {
        for entry in fs::read_dir(dir)? {
            let file = entry?.path();
            if file.extension().is_some_and(|e| e == "idx") {
                fs::remove_file(file)?;
            }
        }
    }
    Ok(())
}

fn identity(root: &Path) -> Result<[u8; 12]> {
    let file = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle and info is writable for the call.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0,
        "Root identity unavailable"
    );
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Linked root"
    );
    let mut bytes = [0; 12];
    for (part, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ]) {
        part.copy_from_slice(&v.to_le_bytes());
    }
    Ok(bytes)
}

fn encode(index: &Index, mut output: impl Write, cancel: &AtomicBool) -> Result<()> {
    let root = index.root.as_os_str().as_encoded_bytes();
    let totals = index.node(0);
    let n = totals.files as usize + totals.folders as usize;
    ensure!(
        !index.mft && n <= MAX_ENTRIES && n * 22 + index.names.len() + root.len() + 64 <= LIMIT,
        "Snapshot too large or privileged"
    );
    const BLOCK: usize = 1024 * 1024;
    let mut data = Vec::with_capacity(BLOCK + 65536 + 22);
    let mut crc = crc32fast::Hasher::new();
    data.extend(MAGIC);
    data.extend(identity(&index.root)?);
    data.extend((root.len() as u32).to_le_bytes());
    data.extend(root);
    data.extend(index.skipped.to_le_bytes());
    data.extend((n as u32).to_le_bytes());
    let cursor = index.cursor.filter(|_| index.has_references());
    data.extend(cursor.map_or(0, |c| c.journal).to_le_bytes());
    data.extend(cursor.map_or(0, |c| c.next).to_le_bytes());
    data.extend(index.node(0).frn.to_le_bytes());
    // Deletion leaves holes to preserve UI IDs. Omit them on disk and
    // translate surviving parents to the compact numbering used by decode.
    let mut remap = (index.nodes.len() != n + 1).then(|| vec![0u32; index.nodes.len()]);
    let mut written = 0u32;
    for (id, node) in index.nodes.iter().enumerate().skip(1) {
        if node.len == 0 {
            continue;
        }
        written += 1;
        let parent = if let Some(ids) = &mut remap {
            ids[id] = written;
            ids[node.parent as usize]
        } else {
            node.parent
        };
        data.extend((parent | ((node.dir as u32) << 31)).to_le_bytes());
        data.extend(node.frn.to_le_bytes());
        data.extend(node.bytes.to_le_bytes());
        data.extend(node.len.to_le_bytes());
        data.extend(&index.names.as_bytes()[node.start..node.start + node.len as usize]);
        if data.len() >= BLOCK {
            ensure!(!cancel.load(Relaxed), "Cancelled");
            crc.update(&data);
            output.write_all(&data)?;
            data.clear();
        }
    }
    ensure!(written as usize == n, "Incomplete index");
    crc.update(&data);
    data.extend(crc.finalize().to_le_bytes());
    output.write_all(&data)?;
    Ok(())
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N]> {
    Ok(bytes
        .split_off(..N)
        .context("Incomplete index")?
        .try_into()
        .unwrap())
}

fn decode(root: &Path, data: &[u8], cancel: &AtomicBool) -> Result<Index> {
    ensure!((40..=LIMIT).contains(&data.len()), "Invalid snapshot size");
    let (mut bytes, check) = data.split_at(data.len() - 4);
    ensure!(
        check == crc32fast::hash(bytes).to_le_bytes(),
        "Snapshot checksum mismatch"
    );
    let version = take::<8>(&mut bytes)?;
    ensure!(
        (version == MAGIC || version == LEGACY) && take::<12>(&mut bytes)? == identity(root)?,
        "Root changed"
    );
    let len = u32::from_le_bytes(take(&mut bytes)?) as usize;
    ensure!(
        bytes.split_off(..len) == Some(root.as_os_str().as_encoded_bytes()),
        "Different folder"
    );
    let mut index = Index::new(root.into());
    index.skipped = u64::from_le_bytes(take(&mut bytes)?);
    let n = u32::from_le_bytes(take(&mut bytes)?) as usize;
    let header = if version == MAGIC {
        let journal = u64::from_le_bytes(take(&mut bytes)?);
        let next = i64::from_le_bytes(take(&mut bytes)?);
        index.set_reference(0, u64::from_le_bytes(take(&mut bytes)?));
        if journal != 0 && next > 0 {
            index.cursor = Some(crate::journal::Cursor { journal, next });
        }
        22
    } else {
        14
    };
    ensure!(
        n <= MAX_ENTRIES && n * (header + 1) <= bytes.len(),
        "Invalid entry count"
    );
    ensure!(crate::scan::headroom(n * 72 + bytes.len()), MemoryLimit);
    index.nodes.reserve_exact(n);
    index.names.reserve_exact(bytes.len() - n * header);
    for i in 1..=n {
        if i.is_multiple_of(4096) {
            ensure!(!cancel.load(Relaxed), "Cancelled");
        }
        let tag = u32::from_le_bytes(take(&mut bytes)?);
        let parent = tag & 0x7fff_ffff;
        let frn = if version == MAGIC {
            u64::from_le_bytes(take(&mut bytes)?)
        } else {
            0
        };
        let size = u64::from_le_bytes(take(&mut bytes)?);
        let len = u16::from_le_bytes(take(&mut bytes)?) as usize;
        let name = std::str::from_utf8(bytes.split_off(..len).context("Incomplete name")?)?;
        ensure!((parent as usize) < i && valid_name(name), "Invalid record");
        let dir = index.node(parent);
        ensure!(
            dir.dir && (dir.count == 0 || dir.first + dir.count == i as Id),
            "Invalid directory"
        );
        let id = index.add(parent, name, tag >> 31 != 0, size);
        index.set_reference(id, frn);
    }
    ensure!(bytes.is_empty(), "Unexpected trailing data");
    ensure!(
        index.cursor.is_none() || index.has_references(),
        "Missing NTFS identity"
    );
    index.finish();
    Ok(index)
}

pub fn load(root: &Path, path: &Path, cancel: &AtomicBool) -> Result<Index> {
    use std::io::Read;
    let f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    ensure!(len <= LIMIT as u64, "Snapshot too large");
    ensure!(crate::scan::headroom(len as usize), MemoryLimit);
    let mut data = Vec::with_capacity(len as usize);
    f.take(LIMIT as u64 + 1).read_to_end(&mut data)?;
    decode(root, &data, cancel)
}

pub fn save(index: &Index, path: &Path, cancel: &AtomicBool) -> Result<()> {
    let folder = path.parent().context("No index folder")?;
    fs::create_dir_all(folder)?;
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    encode(index, &mut tmp, cancel)?;
    ensure!(!cancel.load(Relaxed), "Cancelled");
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_snapshot_is_preview_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let encoded = root.as_os_str().as_encoded_bytes();
        let mut data = LEGACY.to_vec();
        data.extend(identity(root)?);
        data.extend((encoded.len() as u32).to_le_bytes());
        data.extend(encoded);
        data.extend(0u64.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(9u64.to_le_bytes());
        data.extend(4u16.to_le_bytes());
        data.extend(b"test");
        data.extend(crc32fast::hash(&data).to_le_bytes());
        let old = decode(root, &data, &AtomicBool::new(false))?;
        assert_eq!(old.node(0).bytes, 9);
        assert!(old.cursor.is_none());
        Ok(())
    }
    #[test]
    fn deleted_subtrees_are_absent_after_relaunch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let flag = AtomicBool::new(false);
        let mut tree = Index::new(tmp.path().into());
        let removed = tree.add(0, "removed", true, 0);
        let kept = tree.add(0, "keep", true, 0);
        tree.add(removed, "private.txt", false, 30);
        let child = tree.add(kept, "nested", true, 0);
        tree.add(child, "visible", false, 10);
        tree.finish();
        tree.detach(removed);
        let mut bytes = vec![];
        encode(&tree, &mut bytes, &flag)?;
        assert!(!bytes.windows(11).any(|chunk| chunk == b"private.txt"));
        let copy = decode(tmp.path(), &bytes, &flag)?;
        assert_eq!(copy.node(0).bytes, 10);
        assert_eq!(copy.node(0).folders, 2);
        assert_eq!(copy.path(3), tmp.path().join("keep/nested/visible"));
        assert!(copy.search("removed", &flag).is_empty());
        Ok(())
    }
    #[test]
    fn cancelled_replace_keeps_the_last_complete_snapshot() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let path = root.join("sample.idx");
        let flag = AtomicBool::new(false);
        let mut tree = Index::new(root.into());
        tree.add(0, "first", false, 9);
        tree.finish();
        save(&tree, &path, &flag)?;
        flag.store(true, Relaxed);
        let mut next = Index::new(root.into());
        next.add(0, "second", false, 24);
        next.finish();
        assert!(save(&next, &path, &flag).is_err());
        flag.store(false, Relaxed);
        assert_eq!(load(root, &path, &flag)?.node(0).bytes, 9);
        save(&next, &path, &flag)?;
        assert_eq!(load(root, &path, &flag)?.node(0).bytes, 24);
        next.mft = true;
        assert!(save(&next, &path, &flag).is_err());
        Ok(())
    }
    #[test]
    fn snapshot_validates_identity_and_rebuilds_search() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let flag = AtomicBool::new(false);
        let mut t = Index::new(root.into());
        let a = t.add(0, "ảnh", true, 0);
        t.add(0, "b", false, 15);
        t.add(a, "test.txt", false, 99);
        t.finish();
        let mut data = Vec::new();
        encode(&t, &mut data, &flag)?;
        let copy = decode(root, &data, &flag)?;
        assert_eq!(copy.node(0).bytes, 114);
        assert_eq!(copy.children(0), &[1, 2]);
        assert_eq!(copy.search(".TXT", &flag), vec![3]);
        assert_eq!(copy.path(3), t.path(3));
        assert!(decode(tempfile::tempdir()?.path(), &data, &flag).is_err());
        assert!(decode(root, &data[1..], &flag).is_err());
        let mut corrupt = data.clone();
        let last = corrupt.len() - 4;
        corrupt[last - 1] = 0;
        let crc = crc32fast::hash(&corrupt[..last]);
        corrupt[last..].copy_from_slice(&crc.to_le_bytes());
        assert!(decode(root, &corrupt, &flag).is_err());
        Ok(())
    }
}
