# Changelog

## Unreleased

- Browse and search partial results while a long directory scan runs. Stop a refresh without losing the read-only view.
- Sort folder contents in parallel and reduce random memory access when ranking large indexes.
- Refresh large indexes more often while the window is active.
- Save an updated snapshot after deleting items so the next launch can reuse the index.

## [0.1.0](https://github.com/NhanAZ/Tree/releases/tag/v0.1.0) · 2027-01-01

First public release for Windows 10 and 11 x64.

- Explore a drive or folder using a tree, a zoomable treemap and a circular storage map.
- Search names and rank the 100 largest matching files.
- Browse saved indexes during verification and follow file changes on fixed local drives.
- Scan folders with regular permissions or read the NTFS Master File Table with administrator access.
- Review a path in File Explorer, move an item to the Recycle Bin, or confirm permanent deletion.
- Choose light, dark or system appearance. Optionally keep Tree in the tray or launch at sign-in.
- Install for the current user or extract the portable ZIP. Both packages ship with license notices. Each release includes checksums and a detached OpenPGP signature.
