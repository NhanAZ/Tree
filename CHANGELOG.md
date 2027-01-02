# Changelog

## [0.2.0](https://github.com/NhanAZ/Tree/releases/tag/v0.2.0) · 2027-01-02

- Use the NTFS change journal to reconcile a saved index after a full exit. Older snapshots need one directory scan to acquire file references.
- Bound memory use for directory queues, live notifications, snapshots and search. Skip large previews and stop indexing when available memory runs low.
- Stop further device reads after an MFT error. Avoid automatic full-drive retries after lost notifications or incomplete deletions.
- Wait for an explicit scan choice after elevation and show regular-session preferences in administrator mode.
- Update Windows Setup with the Tree Palm icon, installation options and a consistent finish page.
- Browse and search partial results while a long directory scan runs. Stop a refresh without losing the read-only view.
- Sort folder contents in parallel and reduce random memory access when ranking large indexes.
- Refresh large indexes more often while the window is active.
- Check the indexed file identity when available before deleting an item. Reject a replacement even if the size matches.
- Save an updated snapshot after deleting items so the next launch can reuse the index.
- Improve search performance for both rare and common names. Fix tray exit, pasted searches and settings on small windows.

## [0.1.0](https://github.com/NhanAZ/Tree/releases/tag/v0.1.0) · 2027-01-01

First public release for Windows 10 and 11 x64.

- Explore a drive or folder using a tree, a zoomable treemap and a circular storage map.
- Search names and rank the 100 largest matching files.
- Browse saved indexes during verification and follow file changes on fixed local drives.
- Scan folders with regular permissions or read the NTFS Master File Table with administrator access.
- Review a path in File Explorer, move an item to the Recycle Bin, or confirm permanent deletion.
- Choose light, dark or system appearance. Optionally keep Tree in the tray or launch at sign-in.
- Install for the current user or extract the portable ZIP. Both packages ship with license notices. Each release includes checksums and a detached OpenPGP signature.
