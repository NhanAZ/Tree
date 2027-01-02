use crate::{
    index::{Id, Index},
    scan::{Progress, reparse, valid_name},
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use std::{
    fs::{self, File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::atomic::Ordering::Relaxed,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FileDispositionInfo, SetFileInformationByHandle,
        },
        System::Com::*,
        UI::Shell::*,
    },
    core::HSTRING,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Recycle,
    Permanent,
}

// Keep parents open without FILE_SHARE_DELETE while working beneath them.
// OPEN_REPARSE_POINT ensures we inspect a junction itself, never its target.
fn open_dir(path: &Path, access: u32) -> Result<File> {
    let handle = OpenOptions::new()
        .access_mode(access)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)?;
    let meta = handle.metadata()?;
    ensure!(
        meta.is_dir() && !reparse(&meta),
        "Folder changed or is a link"
    );
    Ok(handle)
}

pub(crate) fn pin_dir(path: &Path) -> Result<File> {
    open_dir(path, FILE_READ_ATTRIBUTES.0)
}

fn mark_delete(file: &File) -> std::io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: file owns a valid handle opened with DELETE access, and info is initialized.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|e| std::io::Error::from_raw_os_error(e.code().0))
}

pub fn remove(tree: &Index, id: Id, mode: Mode, progress: &Progress) -> Result<()> {
    ensure!(id != 0, "Cannot remove the scan root");
    let path = tree.path(id);
    ensure!(
        path.is_absolute() && path.starts_with(&tree.root) && path != tree.root,
        "Invalid target"
    );
    let mut parents = Vec::new();
    for dir in path
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        parents.push(pin_dir(dir).with_context(|| format!("Cannot lock {}", dir.display()))?);
    }
    let n = tree.node(id);
    progress
        .total
        .store(1 + n.files as u64 + n.folders as u64, Relaxed);
    match mode {
        Mode::Recycle => {
            validate(tree, id, &path)?;
            recycle(&path)
        }
        Mode::Permanent => permanent(tree, id, &path, progress),
    }
}

fn validate(tree: &Index, id: Id, path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    let n = tree.node(id);
    ensure!(
        valid_name(tree.name(id))
            && !reparse(&meta)
            && meta.is_dir() == n.dir
            && (n.dir || meta.len() == n.bytes),
        "{} changed since the scan",
        path.display()
    );
    Ok(())
}

fn permanent(tree: &Index, id: Id, path: &Path, progress: &Progress) -> Result<()> {
    ensure!(!progress.cancel.load(Relaxed), "Deletion stopped");
    let n = tree.node(id);
    if n.dir {
        let guard = open_dir(path, (DELETE | FILE_READ_ATTRIBUTES).0)?;
        // Only remove indexed entries. New, skipped or inaccessible contents keep the folder alive.
        tree.children(id).par_iter().try_for_each(|&child| {
            permanent(tree, child, &path.join(tree.name(child)), progress)
        })?;
        mark_delete(&guard).with_context(|| format!("Cannot remove {}", path.display()))?;
        drop(guard);
    } else {
        ensure!(
            valid_name(tree.name(id)),
            "{} changed since the scan",
            path.display()
        );
        let file = OpenOptions::new()
            .access_mode((DELETE | FILE_READ_ATTRIBUTES).0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .with_context(|| format!("Cannot remove {}", path.display()))?;
        let meta = file.metadata()?;
        ensure!(
            !reparse(&meta) && !meta.is_dir() && meta.len() == n.bytes,
            "{} changed since the scan",
            path.display()
        );
        mark_delete(&file).with_context(|| format!("Cannot remove {}", path.display()))?;
    }
    progress.done.fetch_add(1, Relaxed);
    Ok(())
}

fn recycle(path: &Path) -> Result<()> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    // Called on a dedicated thread. Release both COM objects before uninitializing the STA.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOperationFlags(
            FOFX_RECYCLEONDELETE
                | FOFX_ADDUNDORECORD
                | FOF_WANTNUKEWARNING
                | FOF_SILENT
                | FOF_NOERRORUI
                | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        operation.DeleteItem(&item, None)?;
        operation.PerformOperations()?;
        ensure!(
            !operation.GetAnyOperationsAborted()?.as_bool(),
            "Recycle operation cancelled"
        );
    }
    ensure!(!path.try_exists()?, "Windows could not recycle this item");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::scan;
    use tempfile::tempdir;

    #[test]
    fn parallel_removal_and_search() -> Result<()> {
        let root = tempdir()?;
        let folder = root.path().join("Bản sao");
        fs::create_dir_all(folder.join("sub"))?;
        for i in 0..128 {
            fs::write(folder.join("sub").join(format!("item-{i}.txt")), b"Tree")?;
        }
        fs::write(root.path().join("keep"), b"keep")?;
        let p = Progress::default();
        let tree = scan(root.path().to_owned(), &p)?;
        assert_eq!(tree.node(0).files, 129);
        assert_eq!(tree.node(0).bytes, 516);
        assert_eq!(tree.node(0).folders, 2);
        let id = tree.search("BẢN", &p.cancel)[0];
        assert_eq!(tree.children(0)[0], id);
        assert_eq!(tree.path(id), folder);
        assert_eq!(tree.search(".TXT", &p.cancel).len(), 128);
        assert!(remove(&tree, 0, Mode::Permanent, &p).is_err());
        let deletion = Progress::default();
        remove(&tree, id, Mode::Permanent, &deletion)?;
        assert_eq!(deletion.done.load(Relaxed), 130);
        assert!(!folder.exists());
        assert!(root.path().join("keep").exists());
        Ok(())
    }

    #[test]
    fn deletion_rejects_changed_files_and_preserves_unindexed_children() -> Result<()> {
        let root = tempdir()?;
        let folder = root.path().join("root");
        fs::create_dir(&folder)?;
        let file = folder.join("file");
        fs::write(&file, b"a")?;
        let tree = scan(root.path().to_owned(), &Progress::default())?;
        fs::write(&file, b"changed")?;
        let p = Progress::default();
        assert!(remove(&tree, 1, Mode::Permanent, &p).is_err());
        assert_eq!(fs::read(&file)?, b"changed");
        fs::write(&file, b"a")?;
        let new = folder.join("new");
        fs::write(&new, b"new")?;
        assert!(remove(&tree, 1, Mode::Permanent, &p).is_err());
        assert_eq!(fs::read(new)?, b"new");
        Ok(())
    }

    #[test]
    fn permanent_deletion_respects_readonly_files() -> Result<()> {
        let root = tempdir()?;
        let file = root.path().join("locked.txt");
        fs::write(&file, b"keep")?;
        let orig = fs::metadata(&file)?.permissions();
        let mut perms = orig.clone();
        perms.set_readonly(true);
        fs::set_permissions(&file, perms)?;
        let tree = scan(root.path().to_owned(), &Progress::default())?;
        assert!(remove(&tree, 1, Mode::Permanent, &Progress::default()).is_err());
        assert!(file.exists());
        fs::set_permissions(&file, orig)?;
        Ok(())
    }

    #[test]
    fn cancelled_jobs_do_no_work() -> Result<()> {
        let root = tempdir()?;
        fs::write(root.path().join("test"), b"keep")?;
        let p = Progress::default();
        let tree = scan(root.path().to_owned(), &p)?;
        p.cancel.store(true, Relaxed);
        assert!(tree.search("t", &p.cancel).is_empty());
        assert!(scan(root.path().to_owned(), &p).is_err());
        assert!(remove(&tree, 1, Mode::Permanent, &p).is_err());
        assert!(root.path().join("test").exists());
        Ok(())
    }

    #[test]
    #[ignore = "moves one disposable test file into the Windows Recycle Bin"]
    fn recycle_test_file() -> Result<()> {
        let root = tempdir()?;
        let path = root.path().join("Tree disposable recycle test.txt");
        fs::write(&path, b"Tree")?;
        let tree = scan(root.path().to_owned(), &Progress::default())?;
        remove(&tree, 1, Mode::Recycle, &Progress::default())?;
        assert!(!path.try_exists()?);
        Ok(())
    }
}
