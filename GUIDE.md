# User guide

A native Windows disk usage explorer built with Rust and GPUI. Tree uses GPUI Kit for native shadcn/ui-style controls and Lucide for icons. Find the largest folders, search their contents by name, and review a selected item without leaving the tree.

## Run

Use **Tree-Setup-Windows-x64.exe** for a per-user installation with a Start menu shortcut and uninstaller. The desktop shortcut, tray mode and sign-in launch are optional. The ZIP contains the same executable for portable use. Both versions share the current user's settings and index folder. Exit a running installed copy before upgrading.

On Windows 10 or 11 x64 with the Microsoft Visual C++ x64 runtime, open `tree.exe` to scan the system drive. Open **New scan** and select a drive or **Scan folder** to choose another location. You can also pass a directory or drive as an argument.

```powershell
.\tree.exe "C:\Projects"
```

**Storage map** shows logical size in powers of 1024. The center shows the scan total. The inner ring shows the largest branches, and each successive ring goes one level deeper. Hover over an individual segment to see its name and size. Click it or a named legend entry to reveal it in the tree. Small branches are grouped to limit drawing work. Toggle the map with the panel button beside the path.

**Tree view** shows the hierarchy. Directory totals include all descendants. Row bars show the share of the immediate parent, with colors matching the top-level branch. **Largest files** lists up to 100 files across all folders, ordered by size. Search in that view to see the largest files matching a name. Double-click a match or press Enter to reveal it in the tree.

**Treemap** divides the current folder into rectangles sized by logical bytes. Large folders show a preview of their contents in matching shades. Hover for the name, size and percentage of the current folder. Click to select. Double-click a folder or its header to zoom in, or double-click a file to reveal it in Tree view. Use the breadcrumb bar or Backspace to go up. Small items can share a tile. Click a grouped tile to jump to its first item in Tree view. Zero-byte items are available in the list.

Switch to Treemap with a folder selected to start there. Search temporarily shows a list across the scan. Clear the query to return to the map. The layout follows [Squarified Treemaps](https://research.tue.nl/en/publications/squarified-treemaps/) by Bruls, Huizing and van Wijk.

Select a row or tile to copy its path, show it in File Explorer or review deletion. Click the scan location in the title bar to copy the root path. The keyboard button in the status bar lists shortcuts.

| Action | Shortcut |
| --- | --- |
| Focus search | Ctrl+F |
| Move selection | Up / Down |
| Expand or collapse | Right / Left or double-click |
| Reveal a search result in the tree | Enter or double-click |
| Open the selected Treemap folder or reveal a file | Enter or double-click |
| Go up one level in Treemap | Backspace |
| Close a dialog or clear search | Esc |
| Rescan | F5 |
| Review a move to the Recycle Bin | Delete |
| Review permanent deletion | Shift+Delete |

## Appearance and administrator access

Open the sliders button beside the window controls. Choose **Light**, **Dark**, or **System**. System is the default and follows changes to Windows app colors. Preferences are stored under `HKCU\Software\Tree\Preferences`.

Wait for the scan to finish or stop it before choosing **Restart as administrator**. Cancelling UAC keeps the original window. The elevated window waits for your choice. **Read MFT** starts a separate full scan of the NTFS drive. **Scan folders** walks the directory tree instead. If an MFT read fails, Tree shows the error and waits for your decision. Administrator access also applies to deletions.

The four background preferences remain visible in administrator mode. Change them in a regular window. Elevated sessions keep their data in memory and never write privileged file names into the regular index.

## Indexing and background use

On local fixed drives in a regular user session, **Save index locally** and **Live updates** are enabled by default. Elevated scans and other drive types use snapshots only, without reading or saving the regular user's cache. No administrator service is installed.

- **Save index locally** stores one snapshot per drive and the last individually scanned folder under `%LOCALAPPDATA%\Tree\Index`. These unencrypted files contain names, hierarchy, sizes, root identity, file references and an optional NTFS journal position, without file contents. Turn this switch off to clear them. Files are limited to 512 MiB and 10 million items per snapshot. An invalid or mismatched snapshot is ignored.
- **NTFS · USN** means Tree caught up using the Windows change journal. The first scan after upgrading an older index builds the file references needed for future launches. On supported fixed NTFS drives, Tree reads journal records from the saved position, checks the affected directories and walks new or replaced branches. Tree recomputes totals and rankings in memory. This works with the app fully closed and does not require a startup entry.
- Tree uses the existing journal with regular user permissions. It never creates, resizes or deletes a journal. A saved position can expire if Windows discards old records. If replay fails, the index remains read-only. Press **F5** for a full scan. Locations without a usable journal position use directory verification on launch.
- A completed scan replaces the saved index. Tree also saves after a successful deletion and periodically checkpoints live changes. Each checkpoint includes the index and its journal position in the same file.
- Without a saved snapshot, a long directory scan can show **Partial results** after about two seconds in the active window. Tree can update this view roughly every twelve seconds while the estimated preview size stays within 128 MiB. Totals, rankings and search results cover only the entries found so far. Direct MFT scans show progress until the complete tree is ready.
- Deletion stays disabled during verification and in partial results. Use the stop button in the status bar to keep the current view read-only. Press **F5** to resume with a fresh scan. A cancelled or failed scan never replaces the saved snapshot.
- **Live updates** uses Windows directory notifications while Tree is running. Tree reads changed parent directories and new subtrees, then recalculates the in-memory index in the background. Small scans check roughly every second. Above 250,000 files, Tree waits about three seconds between batches in the active window and fifteen seconds in the background. If notifications overflow, Tree tries journal recovery. When recovery fails, live updates pause until you press F5. Locked files, missing permissions, hard links, or delayed notifications can leave data stale.
- **Close to system tray** keeps the current window and index in RAM. Click the tray icon or launch Tree again with no arguments to restore the window. Right-click the icon and choose **Exit Tree** to quit.
- **Start with Windows** launches `tree.exe --tray` for the current user at sign-in and enables tray mode. This uses the `TreeStorageExplorer` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Turning off tray mode also turns off sign-in launch. Both options default to off. The installed version provides a stable path for sign-in.

## How scanning works

Regular scans use directory enumeration. For a whole NTFS drive, an administrator can select read-only Master File Table access through [ntfs-ng](https://crates.io/crates/ntfs-ng). The status bar shows the method and elapsed time.

Tree checks available system memory and the process's private memory before large allocations. The scan budget is one quarter of physical RAM, with a minimum of 1 GiB and a maximum of 4 GiB. Tree also leaves a margin for Windows and other applications. These are checks at specific points during a scan. Actual usage can vary between checks.

Directory scans use up to six readers. A single folder can contain up to 500,000 entries, subject to a 64 MiB buffer budget. A full index can hold up to ten million entries and 384 MiB of names. If Tree stops at a limit, select a smaller folder. A failed MFT read stops further device requests for that scan. Reads already in progress may take time to return.

Tree stores names in a shared buffer and reconstructs paths on demand. Search matches case-insensitive substrings of file and folder names. Scanning and search run in the background. GPUI renders only the visible rows.

Hard links count once per name. Compressed and sparse files show logical length. Reparse points, including junctions and some cloud placeholders, are skipped during enumeration. Permissions, inaccessible records, and changes during scanning can also affect totals. The result can differ from Windows' used space and from the bytes a deletion frees.

## Deletion

Both modes require confirmation. When an indexed file identifier is available, Tree compares it with the current item before deletion. A direct MFT scan can check the record number only. Review the selected path before confirming. The scan root cannot be selected for deletion. If the operation is incomplete or Tree cannot update the index safely, the view becomes read-only. Press **F5** when you are ready to rescan.

- **Recycle Bin** delegates the selected item to Windows Shell on a separate thread. A folder moves with all its current contents, including any skipped or newly added files. Windows may ask for confirmation if recycling is unavailable.
- **Permanent deletion** uses Rayon workers to remove indexed files and then empty directories. Stop interrupts pending work. Files already removed cannot be restored by Tree. A changed size, a link, an inaccessible file, or a folder that is still nonempty can leave a partial result.

Tree updates the snapshot after success and rescans after an incomplete operation. Moving an item to the Recycle Bin does not free the bytes on the drive. Rescan to include changes outside the selected branch. Rescan before deleting if the filesystem has changed. Checks on paths, types and file sizes cannot detect every replacement.
