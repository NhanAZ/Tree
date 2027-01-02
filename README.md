<p align="center">
  <img src="docs/images/tree.png" alt="" width="72" height="72">
</p>

<h1 align="center">Tree · Windows disk space analyzer</h1>

<p align="center">
  Find the folders filling your drive, compare their sizes, and jump to the files behind them.
</p>

<p align="center">
  <strong><a href="https://github.com/NhanAZ/Tree/releases/latest/download/Tree-Setup-Windows-x64.exe">Download for Windows x64</a></strong>
  &nbsp; · &nbsp; <a href="https://github.com/NhanAZ/Tree/releases/latest/download/Tree-Portable-Windows-x64.zip">Portable ZIP</a>
  &nbsp; · &nbsp; <a href="https://github.com/NhanAZ/Tree/releases/latest">Release notes and checksums</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/tree-view-dark.png">
  <img src="docs/images/tree-view.png" alt="Tree view with Projects expanded, showing folder totals, share of parent, file and folder counts" width="100%">
</picture>

Tree is a free, open-source disk usage explorer for **Windows 10 and 11 x64**. It runs locally, works without administrator access, and needs no account. The desktop interface is built with Rust and GPUI.

## Where did my disk space go?

| If you want to… | Start here |
| --- | --- |
| Understand what is inside a folder | Expand it in **Tree view**. Colored bars show each item's share of its parent. |
| See which folders take the most space | Open **Treemap**. Larger rectangles represent more bytes. Double-click a folder to zoom in. |
| Find large downloads or backups | Open **Largest files** and type part of a name, such as `.zip`. The list shows up to 100 matches. |
| Check a file before removing it | Select it and choose **Show in File Explorer**. Deletion requires confirmation. |

<details>
<summary>See the same sample drive in Treemap</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/treemap-dark.png">
  <img src="docs/images/treemap.png" alt="Tree shows a sample 113 GB Windows drive as a treemap. Projects leads at 40.64 GB, followed by Media and Backups." width="100%">
</picture>

The screenshots use synthetic files and folders. The circular storage map stays visible as you change views.

</details>

## Get started

1. Run the installer or extract the ZIP. Both packages contain the same `tree.exe`. If Windows reports a missing runtime, install Microsoft's [Visual C++ x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).
2. Open Tree to scan the system drive. Use **New scan** to choose another drive or a folder.
3. Press **Ctrl+F** to search by name, **Enter** to reveal a result, or **F5** to refresh.

To inspect one folder from PowerShell, use the explicit path to the executable. Windows also ships a command named `tree`.

```powershell
.\tree.exe "C:\Projects"
```

## Common questions

### Does Tree scan the whole drive every time?

On supported NTFS drives, Tree uses the Windows change journal to catch up after a full exit. Look for **NTFS · USN**. The first scan after upgrading from 0.1 builds a new index. Future launches check affected folders and new branches. If journal history has expired, press **F5** for a full scan. Other drives may need a full check.

With **Close to system tray** enabled, reopening Tree restores the running window and its index. You can browse partial results during long directory scans. Deletion stays disabled until verification succeeds. See the [user guide](GUIDE.md#indexing-and-background-use) and [earlier benchmarks](BENCHMARK.md).

### Does Tree track changes in real time?

On fixed drives in a regular user session, Tree batches Windows file notifications. Above 250,000 files it waits about 3 seconds between batches in the active window and 15 seconds in the background. Missed changes may require a refresh. **Start with Windows** and **Close to system tray** are optional and off by default.

### Where does Tree store my data?

The index contains file and folder names, sizes, hierarchy, root identity, file references and the saved journal position. It is stored unencrypted under `%LOCALAPPDATA%\Tree\Index`. Turn off **Save index locally** to clear it. Portable and installed copies share settings and snapshots. Tree does not upload your index.

### Do I need administrator rights?

No. For a whole NTFS volume, stop the current scan, choose **Restart as administrator**, then select **Read MFT** to read the Master File Table directly. Elevated sessions skip the regular cache and live watcher. Administrator permissions also apply to deletion.

### Why do the totals differ from Windows?

Tree sums logical file sizes. Hard links, compression, sparse files, inaccessible folders and skipped reparse points can change the totals. A file's displayed size may differ from the space reclaimed by deleting it.

## Documentation

[Website](https://nhanaz.github.io/Tree/) · [User guide](GUIDE.md) · [Verify downloads](SECURITY.md) · [Build and contribute](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Report a bug](https://github.com/NhanAZ/Tree/issues/new)

## License

Tree's original code is released under the [MIT License](LICENSE). See [third-party notices](NOTICE.md) for the adapted GPUI input, Lucide artwork and dependencies.
