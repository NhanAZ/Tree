//! Windows supplies the NTFS file reference with each directory entry. Avoid
//! opening a separate handle per child just to get its identity.
use super::*;
use std::{
    cell::RefCell,
    fs::OpenOptions,
    io,
    mem::offset_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows_sys::Win32::{Foundation::ERROR_NO_MORE_FILES, Storage::FileSystem as win};

pub(crate) struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub frn: u64,
}

fn open(path: &Path) -> io::Result<fs::File> {
    let file = OpenOptions::new()
        .access_mode(win::FILE_LIST_DIRECTORY)
        .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS | win::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if reparse(&file.metadata()?) {
        return Err(io::Error::other("Linked directory"));
    }
    Ok(file)
}

pub fn reference(root: &Path) -> io::Result<u64> {
    handle_ref(&open(root)?)
}

pub fn file_size(path: &Path, frn: u64) -> io::Result<u64> {
    let file = OpenOptions::new()
        .access_mode(win::FILE_READ_ATTRIBUTES)
        .custom_flags(win::FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if reparse(&meta) || !meta.is_file() || handle_ref(&file)? != frn {
        return Err(io::Error::other("File changed while resolving a hard link"));
    }
    Ok(meta.len())
}

fn handle_ref(file: &fs::File) -> io::Result<u64> {
    let mut info = win::BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the directory handle and output live through this synchronous call.
    if unsafe { win::GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64)
}

// Count owned names as well as the entry table. A count limit alone
// permits hundreds of MiB of long UTF-8 names per reader.
fn budget(names: &mut usize, capacity: usize, count: usize) -> io::Result<()> {
    *names += capacity;
    if *names + count.next_power_of_two() * size_of::<Entry>() > 64 << 20 {
        return Err(io::Error::new(io::ErrorKind::OutOfMemory, LIMIT));
    }
    Ok(())
}

pub fn read(path: &Path, p: &Progress) -> io::Result<(Vec<Entry>, u64)> {
    let file = open(path)?;
    thread_local! {static BUF:RefCell<Vec<u64>>=RefCell::new(vec![0;8192]);}
    BUF.with_borrow_mut(|buf| {
        let mut items = Vec::new();
        let mut skipped = 0;
        let mut names = 0;
        let mut records = 0;
        loop {
            if p.cancel.load(Relaxed) || p.limited.load(Relaxed) {
                return Err(io::Error::other("Cancelled"));
            }
            // SAFETY: the u64 buffer is aligned for FILE_ID_BOTH_DIR_INFO.
            if unsafe {
                win::GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    win::FileIdBothDirectoryInfo,
                    buf.as_mut_ptr().cast(),
                    std::mem::size_of_val(buf.as_slice()) as u32,
                )
            } == 0
            {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    break;
                }
                if items.is_empty() && matches!(e.raw_os_error(), Some(1 | 50 | 87)) {
                    return portable(path, p);
                }
                return Err(e);
            }
            let mut offset = 0;
            loop {
                records += 1;
                if records > 500_002 || (records % 4096 == 0 && !headroom(128 << 20)) {
                    return Err(io::Error::new(io::ErrorKind::OutOfMemory, LIMIT));
                }
                type Info = win::FILE_ID_BOTH_DIR_INFO;
                let remain = std::mem::size_of_val(buf.as_slice()) - offset;
                if remain < size_of::<Info>() {
                    return Err(io::Error::other("Short directory record"));
                }
                // SAFETY: offset is aligned and the fixed header fits. Check
                // the full variable name against the record before reading.
                let ptr = unsafe { buf.as_ptr().byte_add(offset).cast::<Info>() };
                let info = unsafe { ptr.read() };
                let step = info.NextEntryOffset as usize;
                let length = info.FileNameLength as usize;
                let name_at = offset_of!(Info, FileName);
                if step > remain
                    || !step.is_multiple_of(8)
                    || !length.is_multiple_of(2)
                    || name_at + length > if step == 0 { remain } else { step }
                {
                    return Err(io::Error::other("Invalid directory record"));
                }
                let units = unsafe {
                    std::slice::from_raw_parts(ptr.byte_add(name_at).cast::<u16>(), length / 2)
                };
                if units != [46] && units != [46, 46] {
                    if info.FileAttributes & win::FILE_ATTRIBUTE_REPARSE_POINT == 0
                        && let Ok(name) = String::from_utf16(units)
                        && valid_name(&name)
                    {
                        budget(&mut names, name.capacity(), items.len() + 1)?;
                        items.push(Entry {
                            name,
                            dir: info.FileAttributes & win::FILE_ATTRIBUTE_DIRECTORY != 0,
                            size: info.EndOfFile as u64,
                            frn: info.FileId as u64,
                        });
                    } else {
                        skipped += 1
                    }
                }
                if step == 0 {
                    break;
                }
                offset += step;
            }
        }
        Ok((items, skipped))
    })
}

fn portable(path: &Path, p: &Progress) -> io::Result<(Vec<Entry>, u64)> {
    let mut items = Vec::new();
    let mut skipped = 0;
    let mut names = 0;
    for (i, entry) in fs::read_dir(path)?.enumerate() {
        if i >= 500_000 || (i.is_multiple_of(4096) && !headroom(128 << 20)) {
            return Err(io::Error::new(io::ErrorKind::OutOfMemory, LIMIT));
        }
        if p.cancel.load(Relaxed) || p.limited.load(Relaxed) {
            return Err(io::Error::other("Cancelled"));
        }
        let entry = entry?;
        let meta = entry.metadata()?;
        if !reparse(&meta)
            && let Ok(name) = entry.file_name().into_string()
            && valid_name(&name)
        {
            budget(&mut names, name.capacity(), items.len() + 1)?;
            items.push(Entry {
                name,
                dir: meta.is_dir(),
                size: meta.len(),
                frn: 0,
            });
        } else {
            skipped += 1
        }
    }
    Ok((items, skipped))
}

#[test]
fn directory_budget_counts_owned_name_bytes() {
    let mut names = 0;
    budget(&mut names, 256, 4).unwrap();
    let error = budget(&mut names, 64 << 20, 5).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::OutOfMemory);
}
