# Windows release checklist

1. Update the version in `Cargo.toml`, `Cargo.lock`, `assets/tree.rc`, the changelog and the project website. Use a clean checkout on Windows x64.
2. Follow [the build guide](CONTRIBUTING.md). Run formatting, Clippy and tests with the lockfile. Review the Windows CI run. Exercise the app on a disposable folder.
3. Install NSIS 3 on the build machine. Run `pwsh -File scripts/Build-Release.ps1` from a developer PowerShell. Pass `-MakeNsis` with a path to `makensis.exe` if it is outside PATH.
4. Check the installer and ZIP against the same release executable. Review dependency notices and verify that the packages exclude personal data, build caches and signing keys.
5. Sign the commit, annotated version tag and checksum file with the maintainer's OpenPGP key. Push the signed commit and tag. Confirm that GitHub shows the commit as verified.
6. Create a draft release with the installer, portable ZIP, `SHA256SUMS` and `SHA256SUMS.asc`. Verify the uploaded hashes and publish. Check the download links and the public release page.

## Index stability checks

Run these tests in separate processes so other tests do not affect the memory samples.

```powershell
$env:RAYON_NUM_THREADS = '4'
cargo test --release --locked stress_index_lifecycle -- --ignored --nocapture
cargo test --release --locked stress_index_three_million -- --ignored --nocapture
cargo test --release --locked real_ntfs_reload -- --ignored --nocapture
```

On pushes, Windows CI also runs `hosted_ntfs_volume` on the hosted runner’s separate scratch drive. It checks the size and record number of a test file and cancels a second MFT read. The test refuses to scan the system drive.

The first two local tests use synthetic entries. The third needs a regular user and a temporary folder on a local NTFS volume with an existing change journal. Compare replay with a fresh scan after moving, deleting and adding entries, including hard links.

Before publishing a scanner change, use a disposable Windows VM with a separate NTFS test volume. Record the build, memory allocation, private memory peak, handle count and elapsed time. Check each of the following.

- Start a large directory scan, cancel it, restart and close the app. Check that pending work drains and the last complete snapshot remains usable.
- Cancel the UAC prompt. Then approve elevation in a separate trial and verify the elevated window waits for a scan choice. Test MFT completion and cancellation on the test volume.
- Exercise live file changes, tray restore and relaunch. Verify totals and compare private memory after repeated idle periods.
- With limited VM memory, check for a clear stop message, a responsive desktop and no automatic full-drive retry. Keep the release on hold if a run stalls, memory keeps growing or results diverge.

## Preview images

Use synthetic files for both Treemap and Tree view. Capture the app at 200% scale and save lossless PNGs for light and dark themes. The current previews use a 1200 × 800 layout rendered at 2400 × 1600 pixels. Capture the application surface before any desktop overlays are added. Check the original images at full size for readable labels, stray pointers and hover effects. Verify the README, website, social preview metadata and release notes all reference the new images.

## Signing

Example signing commands for this release follow. Never place a private key or its passphrase in this repository.

```powershell
git tag -s v0.2.0 -m "Tree 0.2.0"
git verify-tag v0.2.0
gpg --armor --detach-sign --output dist/SHA256SUMS.asc dist/SHA256SUMS
gpg --verify dist/SHA256SUMS.asc dist/SHA256SUMS
```

Use a fresh signature after every rebuild. The checksum list includes the extracted executable as well as both distribution packages. Windows Authenticode signing is separate.
