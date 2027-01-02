//! One outstanding read per watched root. Bound memory during a burst. A lost
//! notification requires journal replay or a user-requested full scan.
use std::{
    collections::HashSet,
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::IO::*};

#[derive(Default)]
pub struct Batch {
    pub paths: HashSet<PathBuf>,
    pub replaced: HashSet<PathBuf>,
    pub overflow: bool,
    bytes: usize,
    pub stopped: bool,
}

impl Batch {
    fn invalidate(&mut self) {
        self.paths.clear();
        self.replaced.clear();
        self.bytes = 0;
        self.overflow = true;
    }

    fn push(&mut self, root: &Path, excluded: Option<&Path>, mut data: &[u8]) {
        if self.overflow {
            return;
        }
        let mut units = Vec::new();
        loop {
            if data.len() < 12 || self.paths.len() >= 8192 {
                self.invalidate();
                return;
            }
            let number =
                |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
            let next = number(0);
            let action = number(4) as u32;
            let len = number(8);
            if len == 0 || len % 2 != 0 || len > data.len() - 12 {
                self.invalidate();
                return;
            }
            units.clear();
            units.extend(
                data[12..12 + len]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|v| u16::from_le_bytes([v[0], v[1]])),
            );
            if let Ok(name) = String::from_utf16(&units) {
                let path = root.join(name);
                if path.starts_with(root) && !excluded.is_some_and(|cache| path.starts_with(cache))
                {
                    let replace =
                        matches!(action, FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME);
                    if !self.paths.contains(&path) {
                        self.bytes += path.capacity();
                    }
                    if replace && !self.replaced.contains(&path) {
                        self.bytes += path.as_os_str().len();
                    }
                    if self.bytes > 4 << 20 {
                        self.invalidate();
                        return;
                    }
                    if replace {
                        self.replaced.insert(path.clone());
                    }
                    self.paths.insert(path);
                }
            } else {
                self.invalidate();
                return;
            }
            if next == 0 {
                break;
            }
            if next < 12 + len || next >= data.len() {
                self.invalidate();
                return;
            }
            data = &data[next..];
        }
    }
}

pub struct Watch {
    pending: Arc<Mutex<Batch>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Watch {
    pub fn new(root: PathBuf) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED | FILE_FLAG_OPEN_REPARSE_POINT,
            )
            .open(&root)?;
        if crate::scan::reparse(&file.metadata()?) {
            return Err(std::io::Error::other("Linked root"));
        }
        let pending = Arc::new(Mutex::new(Batch::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let watch = Self {
            pending: pending.clone(),
            stop: stop.clone(),
        };
        // Close the gap between journal replay and live notifications.
        let (armed, ready) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("Tree changes".into())
            .spawn(move || {
                let mut armed = Some(armed);
                let excluded = crate::index::cache::directory();
                let handle = file.as_raw_handle();
                let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE;
                let mut buf = vec![0u32; 16384];
                while !stop.load(Relaxed) {
                    let mut op = OVERLAPPED::default();
                    let mut size = 0;
                    // SAFETY: the handle has no other pending IO. Both op and
                    // the DWORD-aligned buffer live through completion or cancel.
                    unsafe {
                        if ReadDirectoryChangesW(
                            handle,
                            buf.as_mut_ptr().cast(),
                            65536,
                            1,
                            filter,
                            std::ptr::null_mut(),
                            &mut op,
                            None,
                        ) == 0
                        {
                            break;
                        }
                        if let Some(sender) = armed.take() {
                            let _ = sender.send(());
                        }
                        loop {
                            if GetOverlappedResultEx(handle, &op, &mut size, 500, 0) != 0 {
                                break;
                            }
                            let error = GetLastError();
                            if error == ERROR_NOTIFY_ENUM_DIR {
                                size = 0;
                                break;
                            }
                            if error != WAIT_TIMEOUT || stop.load(Relaxed) {
                                CancelIoEx(handle, &op);
                                GetOverlappedResult(handle, &op, &mut size, 1);
                                pending.lock().unwrap().stopped = true;
                                return;
                            }
                        }
                        let data =
                            std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), size as usize);
                        pending
                            .lock()
                            .unwrap()
                            .push(&root, excluded.as_deref(), data);
                        if size == 0 {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                    }
                }
                pending.lock().unwrap().stopped = true;
            })?;
        ready
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| std::io::Error::other("Notification setup failed"))?;
        Ok(watch)
    }

    pub fn take(&self) -> Batch {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watcher_observes_nested_writes() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let sub = tmp.path().join("sub");
        std::fs::create_dir(&sub)?;
        let watch = Watch::new(tmp.path().into())?;
        let path = sub.join("ảnh.txt");
        for _ in 0..40 {
            std::fs::write(&path, "hello")?;
            std::thread::sleep(std::time::Duration::from_millis(50));
            if watch.take().paths.contains(&path) {
                return Ok(());
            }
        }
        anyhow::bail!("No update")
    }
    #[test]
    fn long_paths_overflow_once_and_release_buffers() {
        let root = Path::new("T:/");
        let mut batch = Batch::default();
        for n in 0..512 {
            let mut record = vec![0u8; 12];
            record[4..8].copy_from_slice(&FILE_ACTION_ADDED.to_le_bytes());
            let name = format!("{n}/{}", "long/".repeat(1800));
            record[8..12].copy_from_slice(&((2 * name.len()) as u32).to_le_bytes());
            record.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            batch.push(root, None, &record);
        }
        assert!(batch.overflow && batch.paths.is_empty() && batch.replaced.is_empty());
        assert_eq!(batch.bytes, 0);
    }

    #[test]
    fn loss_requires_rescan() {
        let mut batch = Batch::default();
        batch.push(Path::new("C:\\"), None, &[]);
        assert!(batch.overflow);
    }
}
