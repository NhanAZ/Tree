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
        Arc, LazyLock, Mutex, OnceLock, Weak,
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
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return false;
    }
    private_usage().is_some_and(|used| {
        fits(
            m.ullTotalPhys,
            m.ullAvailPhys.min(m.ullAvailPageFile),
            used,
            bytes as u64,
        )
    })
}

fn fits(total: u64, available: u64, used: u64, extra: u64) -> bool {
    let reserve = (total / 10).clamp(768 << 20, 2048 << 20);
    let budget = (total / 4).clamp(1 << 30, 4 << 30);
    available > extra.saturating_add(reserve) && used.saturating_add(extra) <= budget
}

pub(crate) fn private_usage() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the extended structure includes the base fields and cb
    // advertises the full writable buffer. The pseudo-handle is borrowed.
    let ok = unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb)
    };
    (ok != 0).then_some(counters.PrivateUsage as u64)
}

pub(crate) const LIMIT: &str = "Indexing stopped to limit memory use. Try a smaller folder.";
pub(crate) const MAX_ITEMS: usize = 10_000_000;

impl Progress {
    // Clone at a directory boundary, then release the writer before computing
    // totals and search order. Only called on a background thread.
    pub fn preview(&self) -> Option<Index> {
        let tree = self.building.lock().unwrap().upgrade()?;
        let mut snapshot = tree.lock().unwrap().preview(&self.cancel).ok()?;
        snapshot.finish_checked(&self.cancel).ok()?;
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
    index.finish_checked(&progress.cancel)?;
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
    let source = CheckedSource {
        device,
        progress,
        failure: OnceLock::new(),
    };
    let result = read_volume(root, &source, progress);
    if let Some(error) = source.failure.get() {
        anyhow::bail!("MFT scan stopped: {error}");
    }
    result
}

// ntfs-ng can retry a failed chunk record by record. Stop at the device
// boundary so these fallback reads never reach a failing disk.
struct CheckedSource<'a, S> {
    device: S,
    progress: &'a Progress,
    failure: OnceLock<String>,
}

impl<S: ReadAt> ReadAt for CheckedSource<'_, S> {
    fn len(&self) -> u64 {
        self.device.len()
    }
    fn alignment(&self) -> usize {
        self.device.alignment()
    }
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if self.progress.cancel.load(Relaxed) {
            return Err(std::io::ErrorKind::Other.into());
        }
        let result = if headroom(128 << 20) {
            self.device.read_exact_at(offset, buf)
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::OutOfMemory, LIMIT))
        };
        if let Err(error) = &result {
            self.progress.cancel.store(true, Relaxed);
            let _ = self.failure.set(error.to_string());
        }
        result
    }
}

fn read_volume(root: &Path, device: impl ReadAt, progress: &Progress) -> Result<Index> {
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
    ensure!(
        usage.len() <= MAX_ITEMS && headroom(usage.len() * 64),
        LIMIT
    );
    let (offsets, members) = group(&usage.parents(threads), usage.index.len());
    let mut stack = vec![(0, root_dir)];
    let mut seen = vec![false; usage.index.len()];
    let mut tree = Index::new(root.to_owned());
    ensure!(
        members.len() <= MAX_ITEMS && headroom(members.len() * 110),
        LIMIT
    );
    tree.reserve_batch(members.len(), members.len() * 24)?;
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
                ensure!(headroom(128 << 20), LIMIT);
            }
            let Some((entry, name)) = usage.entry(id) else {
                continue;
            };
            if entry.flags & usage_flags::REPARSE_POINT != 0 || !valid_name(name) {
                tree.skipped += 1;
                continue;
            }
            tree.reserve_batch(1, name.len())?;
            // The MFT projection exposes the record number without the sequence.
            let child =
                tree.add_with_ref(parent, name, entry.is_directory(), entry.size, entry.record);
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
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > u16::MAX as usize {
        return false;
    }
    if matches!(bytes[bytes.len() - 1], b' ' | b'.') {
        return false;
    }
    let mut ascii = true;
    for &b in bytes {
        if matches!(b, b'\\' | b'/' | b':' | 0) {
            return false;
        }
        ascii &= b < 0x80;
    }
    ascii || !name.contains('\u{fffd}')
}

pub fn reparse(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

pub(crate) fn walk(root: PathBuf, progress: &Progress, hint: (usize, usize)) -> Result<Index> {
    let mut index = Index::new(root.clone());
    index.set_reference(0, entries::reference(&root).unwrap_or_default());
    index.reserve_snapshot(hint)?;
    extend(index, 0, root, progress)
}

static READERS: LazyLock<Result<rayon::ThreadPool, rayon::ThreadPoolBuildError>> =
    LazyLock::new(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(rayon::current_num_threads().min(6))
            .thread_name(|i| format!("Tree directory {i}"))
            .build()
    });

pub(crate) fn read_many(
    paths: &[PathBuf],
    progress: &Progress,
) -> Result<Vec<std::io::Result<entries::Entries>>> {
    use rayon::prelude::*;
    let pool = READERS
        .as_ref()
        .map_err(|e| anyhow::anyhow!("Directory workers unavailable: {e}"))?;
    Ok(pool.install(|| {
        paths
            .par_iter()
            .map(|path| entries::read(path, progress))
            .collect()
    }))
}

pub(crate) fn extend(
    index: Index,
    parent: Id,
    root: PathBuf,
    progress: &Progress,
) -> Result<Index> {
    // Blocking directory reads must not starve search or preview sorting on
    // Rayon's global pool, especially on a cold drive.
    ensure!(!progress.cancel.load(Relaxed), "Cancelled");
    let tree = Arc::new(Mutex::new(index));
    if parent == 0 {
        *progress.building.lock().unwrap() = Arc::downgrade(&tree);
    }
    let pending = Mutex::new(Work {
        ids: Vec::new(),
        workers: 1,
    });
    let first = entries::read(&root, progress)?;
    let pool = READERS
        .as_ref()
        .map_err(|e| anyhow::anyhow!("Directory workers unavailable: {e}"))?;
    pool.scope(|scope| drain(scope, &tree, &pending, progress, Some((parent, first))));
    ensure!(
        !progress.limited.load(Relaxed),
        crate::index::cache::MemoryLimit
    );
    ensure!(!progress.cancel.load(Relaxed), "Cancelled");
    Ok(std::mem::take(&mut *tree.lock().unwrap()))
}

// Only queue compact IDs. Each pending directory needs one u32.
// A worker retires under the same lock used to schedule new workers, so
// draining the last batch cannot strand newly discovered directories.
struct Work {
    ids: Vec<Id>,
    workers: usize,
}

fn drain<'s>(
    scope: &rayon::Scope<'s>,
    tree: &'s Mutex<Index>,
    pending: &'s Mutex<Work>,
    progress: &'s Progress,
    mut initial: Option<(Id, entries::Entries)>,
) {
    while !progress.cancel.load(Relaxed) && !progress.limited.load(Relaxed) {
        let (parent, batch) = if let Some(first) = initial.take() {
            first
        } else {
            let parent = {
                let mut work = pending.lock().unwrap();
                let Some(id) = work.ids.pop() else {
                    work.workers -= 1;
                    return;
                };
                id
            };
            let path = tree.lock().unwrap().path(parent);
            match entries::read(&path, progress) {
                Ok(items) => (parent, items),
                Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => {
                    progress.limited.store(true, Relaxed);
                    return;
                }
                Err(_) => {
                    tree.lock().unwrap().skipped += 1;
                    continue;
                }
            }
        };
        let mut index = tree.lock().unwrap();
        if progress.cancel.load(Relaxed) || progress.limited.load(Relaxed) {
            return;
        }
        let (n, _) = index.capacity_hint();
        if (n / 16384 != (n + batch.items.len()) / 16384 && !headroom(192 << 20))
            || index
                .reserve_batch(batch.items.len(), batch.names.len())
                .is_err()
        {
            progress.limited.store(true, Relaxed);
            return;
        }
        index.skipped += batch.skipped;
        let first = index.add_batch(parent, &batch);
        drop(index);
        progress.done.fetch_add(batch.items.len() as u64, Relaxed);
        let dirs = batch.items.iter().filter(|e| e.dir).count();
        if dirs == 0 {
            continue;
        }
        let mut work = pending.lock().unwrap();
        if work.ids.try_reserve(dirs).is_err() {
            progress.limited.store(true, Relaxed);
            return;
        }
        work.ids.extend(
            batch
                .items
                .iter()
                .enumerate()
                .filter(|(_, e)| e.dir)
                .map(|(i, _)| first + i as Id),
        );
        let extra =
            (rayon::current_num_threads() - work.workers).min(work.ids.len().saturating_sub(1));
        work.workers += extra;
        drop(work);
        for _ in 0..extra {
            scope.spawn(move |scope| drain(scope, tree, pending, progress, None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntfs_ng::testing::image::{Content, FileSpec, ImageBuilder, ImageConfig, ROOT};
    #[test]
    fn headroom_fails_closed_before_pressure() {
        const GIB: u64 = 1 << 30;
        assert!(fits(16 * GIB, 5 * GIB, GIB, GIB));
        assert!(!fits(16 * GIB, 2 * GIB, GIB, GIB));
        assert!(!fits(16 * GIB, 6 * GIB, 4 * GIB, 1));
        assert!(!fits(8 * GIB, 4 * GIB, 1, u64::MAX));
        assert!(private_usage().unwrap() > 0);
    }

    #[test]
    fn device_failure_and_cancel_prevent_retry_io() {
        #[derive(Default)]
        struct BadDisk(AtomicU64);
        impl ReadAt for BadDisk {
            fn len(&self) -> u64 {
                4 << 20
            }
            fn alignment(&self) -> usize {
                4096
            }
            fn read_exact_at(&self, _: u64, _: &mut [u8]) -> std::io::Result<()> {
                self.0.fetch_add(1, Relaxed);
                Err(std::io::Error::other("simulated disk error"))
            }
        }
        for cancelled in [false, true] {
            let p = Progress::default();
            p.cancel.store(cancelled, Relaxed);
            let disk = CheckedSource {
                device: BadDisk::default(),
                progress: &p,
                failure: OnceLock::new(),
            };
            assert_eq!(disk.alignment(), 4096);
            for record in 0..2048 {
                assert!(disk.read_exact_at(record * 1024, &mut [0; 1024]).is_err());
            }
            assert_eq!(disk.device.0.load(Relaxed), u64::from(!cancelled));
            assert!(p.cancel.load(Relaxed));
            assert_eq!(disk.failure.get().is_some(), !cancelled);
        }
    }

    #[test]
    fn cancelled_queue_abandons_pending_ids() {
        let progress = Progress::default();
        let tree = Mutex::new(Index::new("T:/".into()));
        let pending = Mutex::new(Work {
            ids: vec![1; 100_000],
            workers: 1,
        });
        progress.cancel.store(true, Relaxed);
        rayon::scope(|scope| drain(scope, &tree, &pending, &progress, None));
        assert_eq!(pending.lock().unwrap().ids.len(), 100_000);
        assert_eq!(progress.done.load(Relaxed), 0);
    }

    #[test]
    fn wide_and_deep_walk_drains_all_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        for i in 0..96 {
            let folder = root.join(i.to_string()).join("child");
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("data"), b"test")?;
        }
        let mut deep = root.to_owned();
        for _ in 0..48 {
            deep.push("d");
        }
        fs::create_dir_all(&deep)?;
        for _ in 0..4 {
            let p = Progress::default();
            let tree = scan(root.into(), &p)?;
            assert_eq!(tree.node(0).folders, 96 * 2 + 48);
            assert_eq!(tree.node(0).files, 96);
            assert_eq!(tree.node(0).bytes, 384);
            assert_eq!(p.done.load(Relaxed), 96 * 3 + 48);
            assert!(tree.find_path(&deep).is_some());
            assert!(p.preview().is_none());
        }
        Ok(())
    }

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

#[test]
#[ignore = "uses only a GitHub hosted Windows runner's separate temporary volume"]
fn hosted_ntfs_volume() -> Result<()> {
    use std::env;
    ensure!(
        env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            && crate::admin::elevated(),
        "Requires an elevated disposable CI runner"
    );
    let scratch = PathBuf::from(env::var_os("RUNNER_TEMP").unwrap());
    let root = scratch.ancestors().last().unwrap();
    ensure!(
        is_drive(root)
            && !root
                .to_string_lossy()
                .eq_ignore_ascii_case(&format!("{}\\", env::var("SystemDrive")?)),
        "Requires a separate runner volume"
    );
    let tmp = tempfile::tempdir_in(&scratch)?;
    let sample = tmp.path().join("tree-ntfs-test-sample.bin");
    fs::write(&sample, [42; 4097])?;
    let p = Progress::default();
    let started = std::time::Instant::now();
    let tree = scan(root.to_owned(), &p)?;
    ensure!(tree.mft, "MFT scan expected");
    let frn = entries::handle_ref(&fs::File::open(&sample)?)? & 0x0000_ffff_ffff_ffff;
    let hits = tree.search("tree-ntfs-test-sample.bin", &p.cancel);
    ensure!(
        hits.iter()
            .any(|&id| tree.node(id).bytes == 4097 && tree.node(id).frn == frn),
        "Sample missing from MFT"
    );
    eprintln!(
        "Indexed {} records in {:?}, private bytes {:?}",
        p.total.load(Relaxed),
        started.elapsed(),
        private_usage()
    );
    drop(tree);
    let p = Progress::default();
    std::thread::scope(|scope| {
        let scan = scope.spawn(|| raw_volume(root, &p));
        while !scan.is_finished() && p.total.load(Relaxed) == 0 {
            std::thread::yield_now();
        }
        p.cancel.store(true, Relaxed);
        ensure!(
            scan.join().unwrap().is_err() && p.total.load(Relaxed) > 0,
            "Expected cancellation after volume setup"
        );
        Ok(())
    })
}
