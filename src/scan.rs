pub(crate) mod entries;
use crate::index::{Id, Index};
use anyhow::{Result, ensure};
use ntfs_ng::{
    boot::BootSector,
    index::{PathPolicy, group},
    mft::Mft,
    scan::Scan,
    source::{Device, DeviceOptions, ReadAt, read_at},
    usage::{Usage, usage_flags},
};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};
use windows::{
    Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetLogicalDrives},
    core::HSTRING,
};

#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub journal: AtomicBool,
    pub mft: AtomicBool,
    pub directory_only: AtomicBool,
    pub sorting: AtomicBool,
    pub(crate) limited: AtomicBool,
    building: Mutex<Weak<Mutex<Index>>>,
}

// Leave headroom for Windows and other applications even when the page
// file can still expand. Bound heap growth independently of this check.
pub fn headroom(bytes: usize) -> bool {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: m is initialized and uses the expected size.
    unsafe {
        GlobalMemoryStatusEx(&mut m) != 0
            && m.ullAvailPhys.min(m.ullAvailPageFile) > (bytes as u64).saturating_add(768 << 20)
    }
}

pub(crate) const LIMIT: &str = "Indexing stopped to limit memory use. Try a smaller folder.";
pub(crate) const MAX_ITEMS: usize = 10_000_000;

impl Progress {
    // Clone at a directory boundary, then release the writer before computing
    // totals and search order. Only called on a background thread.
    pub fn preview(&self) -> Option<Index> {
        let tree = self.building.lock().unwrap().upgrade()?;
        let mut snapshot = {
            let index = tree.lock().unwrap();
            let (n, names) = index.capacity_hint();
            if self.cancel.load(Relaxed) || n == 0 || n > 3_000_000 || !headroom(n * 80 + names) {
                return None;
            }
            index.clone()
        };
        snapshot.finish();
        Some(snapshot)
    }
}

pub fn drives() -> Vec<String> {
    // Only list local fixed and removable media. Network paths can be picked manually.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, letter)| format!("{letter}:\\"))
        .filter(|path| matches!(unsafe { GetDriveTypeW(&HSTRING::from(path)) }, 2 | 3))
        .collect()
}

pub fn is_drive(path: &Path) -> bool {
    let b = path.as_os_str().as_encoded_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && &b[1..] == b":\\"
}

pub fn fixed(root: &Path) -> bool {
    root.ancestors().last().is_some_and(|volume| {
        is_drive(volume) && unsafe { GetDriveTypeW(&HSTRING::from(volume.as_os_str())) } == 3
    })
}

#[cfg(test)]
pub fn scan(root: PathBuf, progress: &Progress) -> Result<Index> {
    scan_with_hint(root, progress, (0, 0))
}

pub fn scan_with_hint(root: PathBuf, progress: &Progress, hint: (usize, usize)) -> Result<Index> {
    ensure!(
        root.is_absolute() && fs::metadata(&root)?.is_dir(),
        "Select a directory or drive"
    );
    ensure!(headroom(hint.0 * 80 + hint.1), LIMIT);
    let mut index =
        if is_drive(&root) && crate::admin::elevated() && !progress.directory_only.load(Relaxed) {
            progress.mft.store(true, Relaxed);
            let result = raw_volume(&root, progress);
            progress.mft.store(false, Relaxed);
            result?
        } else {
            let cursor = if !crate::admin::elevated() && fixed(&root) {
                crate::journal::cursor(&root)
            } else {
                None
            };
            let mut tree = walk(root, progress, hint)?;
            if cursor.is_some() && tree.has_references() {
                tree.cursor = cursor
            }
            tree
        };
    ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
    ensure!(headroom(index.capacity_hint().0 * 20), LIMIT);
    progress.sorting.store(true, Relaxed);
    index.finish();
    Ok(index)
}

fn raw_volume(root: &Path, progress: &Progress) -> Result<Index> {
    let volume = format!(r"\\.\{}:", root.as_os_str().as_encoded_bytes()[0] as char);
    let device = Device::open(
        volume,
        DeviceOptions {
            unbuffered: true,
            ..Default::default()
        },
    )?;
    ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
    let mut sector = [0; 4096];
    read_at(&device, 0, &mut sector)?;
    let boot = BootSector::parse(&sector)?;
    ensure!(boot.is_ntfs(), "Not NTFS");
    let mft = Mft::from_volume(device, &boot)?;
    ensure!(
        mft.problems().is_empty(),
        "Incomplete MFT map: {:?}",
        mft.problems()
    );
    read_mft(root, &mft, progress)
}

fn read_mft<S: ReadAt>(root: &Path, mft: &Mft<S>, progress: &Progress) -> Result<Index> {
    let threads = rayon::current_num_threads().min(3);
    let slots = mft.records() as usize;
    ensure!(slots <= MAX_ITEMS && headroom(slots * 384), LIMIT);
    progress.total.store(mft.records(), Relaxed);
    let scan = Scan::new(mft)
        .threads(threads)
        .chunk_bytes(2 << 20)
        .progress(&progress.done)
        .cancel(&progress.cancel);
    ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
    let usage = Usage::scan(&scan, mft.records(), PathPolicy::LIVE)?;
    ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
    let root_dir = usage
        .index
        .directory(5)
        .ok_or_else(|| anyhow::anyhow!("Missing NTFS root"))?;
    ensure!(headroom(slots * 64), LIMIT);
    let (offsets, members) = group(&usage.parents(threads), usage.index.len());
    let mut stack = vec![(0, root_dir)];
    let mut seen = vec![false; usage.index.len()];
    let mut tree = Index::new(root.to_owned());
    ensure!(
        members.len() <= MAX_ITEMS && headroom(members.len() * 110),
        LIMIT
    );
    tree.reserve_entries(members.len());
    tree.mft = true;
    while let Some((parent, d)) = stack.pop() {
        ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
        let dir = d as usize;
        if std::mem::replace(&mut seen[dir], true) {
            continue;
        }
        for &id in &members[offsets[dir] as usize..offsets[dir + 1] as usize] {
            if tree.next_id().is_multiple_of(16384) {
                ensure!(!progress.cancel.load(Relaxed), "Scan cancelled");
                ensure!(
                    headroom(128 << 20) && tree.capacity_hint().1 <= 384 << 20,
                    LIMIT
                );
            }
            let Some((entry, name)) = usage.entry(id) else {
                continue;
            };
            if entry.flags & usage_flags::REPARSE_POINT != 0 || !valid_name(name) {
                tree.skipped += 1;
                continue;
            }
            let child = tree.add(parent, name, entry.is_directory(), entry.size);
            if entry.is_directory()
                && let Some(next) = usage.index.directory(entry.record)
            {
                stack.push((child, next));
            }
        }
    }
    ensure!(
        !usage.is_empty() && offsets[root_dir as usize + 1] > offsets[root_dir as usize],
        "No root entries"
    );
    Ok(tree)
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .as_bytes()
            .iter()
            .any(|b| matches!(b, b'\\' | b'/' | b':' | 0))
        && !name.contains('\u{fffd}')
        && !name.ends_with([' ', '.'])
}

pub fn reparse(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

pub(crate) fn walk(root: PathBuf, progress: &Progress, hint: (usize, usize)) -> Result<Index> {
    // Blocking directory reads must not starve search or preview sorting on
    // Rayon's global pool, especially on a cold drive.
    static READERS: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(rayon::current_num_threads().min(6))
            .thread_name(|i| format!("Tree directory {i}"))
            .build()
            .expect("directory workers")
    });
    let entries = entries::read(&root, progress)?;
    let mut index = Index::new(root.clone());
    index.set_reference(0, entries::reference(&root).unwrap_or_default());
    index.reserve_snapshot(hint);
    let tree = Arc::new(Mutex::new(index));
    *progress.building.lock().unwrap() = Arc::downgrade(&tree);
    READERS.scope(|scope| visit(scope, &tree, root, entries, 0, progress));
    ensure!(!progress.limited.load(Relaxed), LIMIT);
    ensure!(!progress.cancel.load(Relaxed), "Cancelled");
    let built = std::mem::take(&mut *tree.lock().unwrap());
    Ok(built)
}

fn visit<'s>(
    scope: &rayon::Scope<'s>,
    tree: &'s Mutex<Index>,
    path: PathBuf,
    (batch, skipped): (Vec<entries::Entry>, u64),
    parent: Id,
    progress: &'s Progress,
) {
    if progress.cancel.load(Relaxed) || progress.limited.load(Relaxed) {
        return;
    }
    let first = {
        let mut index = tree.lock().unwrap();
        let (n, names) = index.capacity_hint();
        if n + batch.len() > MAX_ITEMS
            || names + batch.iter().map(|e| e.name.len()).sum::<usize>() > 384 << 20
            || (n / 16384 != (n + batch.len()) / 16384 && !headroom(192 << 20))
        {
            progress.limited.store(true, Relaxed);
            return;
        }
        index.skipped += skipped;
        progress.done.fetch_add(batch.len() as u64, Relaxed);
        let first = index.next_id();
        for entry in &batch {
            let id = index.add(parent, &entry.name, entry.dir, entry.size);
            index.set_reference(id, entry.frn);
        }
        first
    };
    for (offset, entry) in batch.into_iter().enumerate() {
        if !entry.dir {
            continue;
        }
        let id = first + offset as Id;
        let child = path.join(entry.name);
        scope.spawn(move |scope| {
            if progress.cancel.load(Relaxed) || progress.limited.load(Relaxed) {
                return;
            }
            match entries::read(&child, progress) {
                Ok(items) => visit(scope, tree, child, items, id, progress),
                Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => {
                    progress.limited.store(true, Relaxed)
                }
                Err(_) => tree.lock().unwrap().skipped += 1,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntfs_ng::testing::image::{Content, FileSpec, ImageBuilder, ImageConfig, ROOT};
    #[test]
    fn fragmented_volume() -> Result<()> {
        let mut image = ImageBuilder::new(ImageConfig {
            mft_fragments: 3,
            mft_in_extensions: true,
            ..Default::default()
        });
        let dir = image.add(FileSpec::directory("Music", ROOT));
        image.add(FileSpec::file(
            "track.wav",
            dir,
            Content::Fragmented(vec![42; 32768], 3),
        ));
        image.add(FileSpec::file(
            "cover.png",
            dir,
            Content::Resident(vec![42; 14]),
        ));
        let mut gone = FileSpec::file("gone.txt", ROOT, Content::Resident(vec![0; 7]));
        gone.deleted = true;
        image.add(gone);
        let disk = image.build().bytes;
        let boot = BootSector::parse(&disk)?;
        let mft = Mft::from_volume(disk, &boot)?;
        let mut tree = read_mft(Path::new("T:\\"), &mft, &Progress::default())?;
        tree.finish();
        assert!(tree.mft);
        assert_eq!(tree.node(0).bytes, 32782);
        assert_eq!(tree.node(0).files, 2);
        assert_eq!(tree.node(0).folders, 1);
        assert_eq!(
            tree.path(tree.children(tree.children(0)[0])[0]),
            Path::new(r"T:\Music\track.wav")
        );
        Ok(())
    }
}

#[test]
fn previews_are_isolated_and_cancellable() {
    let p = Progress::default();
    let building = Arc::new(Mutex::new(Index::new(PathBuf::from(r"T:\"))));
    *p.building.lock().unwrap() = Arc::downgrade(&building);
    assert!(p.preview().is_none());
    let folder = building.lock().unwrap().add(0, "folder", true, 0);
    building.lock().unwrap().add(folder, "first", false, 13);
    let first = p.preview().unwrap();
    building.lock().unwrap().add(folder, "second", false, 17);
    let second = p.preview().unwrap();
    assert_eq!(first.node(0).bytes, 13);
    assert!(first.search("second", &p.cancel).is_empty());
    assert_eq!(second.node(0).bytes, 30);
    assert_eq!(second.node(0).files, 2);
    assert_eq!(second.children(folder), &[3, 2]);
    assert_eq!(building.lock().unwrap().node(0).bytes, 0);
    p.cancel.store(true, Relaxed);
    assert!(p.preview().is_none());
    drop(building);
    assert!(p.building.lock().unwrap().upgrade().is_none());
}

#[test]
#[ignore = "read-only scan of TREE_BENCH_ROOT with search timings"]
fn measure_scan() -> Result<()> {
    use std::time::Instant;
    let root = std::env::var_os("TREE_BENCH_ROOT").expect("specify a drive or directory");
    let p = Progress::default();
    let start = Instant::now();
    let root = PathBuf::from(root);
    let index = if std::env::var_os("TREE_BENCH_MFT").as_deref() == Some(std::ffi::OsStr::new("1"))
    {
        ensure!(is_drive(&root), "The MFT benchmark needs a drive root");
        let mut tree = raw_volume(&root, &p)?;
        eprintln!("MFT read and tree assembly: {:?}", start.elapsed());
        tree.finish();
        tree
    } else if std::env::var_os("TREE_BENCH_PREVIEW").is_some() {
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| scan(root, &p));
            std::thread::sleep(std::time::Duration::from_secs(2));
            let preview = p.preview();
            if let Some(snapshot) = &preview {
                eprintln!(
                    "Searchable preview: {} entries in {:?}",
                    snapshot.capacity_hint().0,
                    start.elapsed()
                );
            }
            worker.join().unwrap()
        })?
    } else {
        scan(root, &p)?
    };
    let n = index.node(0);
    eprintln!(
        "MFT={} files={} directories={} skipped={} elapsed={:?}",
        index.mft,
        n.files,
        n.folders,
        index.skipped,
        start.elapsed()
    );
    for query in ["kernel32", ".dll", "a", "window"] {
        let now = Instant::now();
        let hits = index.search(query, &p.cancel);
        eprintln!("{query:?} {} hits in {:?}", hits.len(), now.elapsed());
        assert!(
            hits.windows(2)
                .all(|w| index.node(w[0]).bytes >= index.node(w[1]).bytes)
        );
    }
    if !index.mft {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("bench.idx");
        let now = Instant::now();
        crate::index::cache::save(&index, &path, &p.cancel)?;
        eprintln!(
            "Snapshot saved in {:?}, {} bytes",
            now.elapsed(),
            path.metadata()?.len()
        );
        let now = Instant::now();
        let copy = crate::index::cache::load(&index.root, &path, &p.cancel)?;
        eprintln!("Snapshot loaded and sorted in {:?}", now.elapsed());
        assert_eq!(copy.node(0).bytes, n.bytes);
        assert_eq!(copy.node(0).files, n.files);
        assert_eq!(copy.node(0).folders, n.folders);
    }
    Ok(())
}

#[test]
fn large_mft_in_memory() -> Result<()> {
    use ntfs_ng::testing::corpus::{CorpusConfig, mft};
    // Give the generated records room for all attributes. The generator can
    // omit a reparse attribute from a crowded 1 KiB slot but retain its tag
    // in the reference data.
    let (raw, truth) = mft(&CorpusConfig {
        record_size: 2048,
        ..CorpusConfig::realistic(100_000)
    });
    let mft = Mft::from_file(raw)?;
    let start = std::time::Instant::now();
    let mut tree = read_mft(Path::new("T:\\"), &mft, &Progress::default())?;
    tree.finish();
    eprintln!(
        "100,000 in-memory MFT slots scanned and indexed in {:?}",
        start.elapsed()
    );
    let expected = truth
        .files
        .iter()
        .filter(|f| f.in_use && f.reparse.is_none() && f.reference.record >= 16)
        .flat_map(|f| {
            f.names
                .iter()
                .filter(|n| n.namespace != ntfs_ng::value::Namespace::Dos)
                .map(|_| f.size)
        })
        .sum::<u64>();
    assert_eq!(tree.node(0).bytes, expected);
    Ok(())
}
