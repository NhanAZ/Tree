# Windows release checklist

1. Update the version in `Cargo.toml`, `Cargo.lock`, `assets/tree.rc`, the changelog and the project website. Use a clean checkout on Windows x64.
2. Follow [the build guide](CONTRIBUTING.md). Run formatting, Clippy and tests with the lockfile. Review the Windows CI run. Exercise the app on a disposable folder.
3. Install NSIS 3 on the build machine. Run `pwsh -File scripts/Build-Release.ps1` from a developer PowerShell. Pass `-MakeNsis` with a path to `makensis.exe` if it is outside PATH.
4. Check the installer and ZIP against the same release executable. Review dependency notices and verify that the packages exclude personal data, build caches and signing keys.
5. Sign the commit, annotated version tag and checksum file with the maintainer's OpenPGP key. Push the signed commit and tag. Confirm that GitHub shows the commit as verified.
6. Create a draft release with the installer, portable ZIP, `SHA256SUMS` and `SHA256SUMS.asc`. Verify the uploaded hashes and publish. Check the download links and the public release page.

## Preview images

Use synthetic files for both Treemap and Tree view. Capture the app at 200% scale and save lossless PNGs for light and dark themes. The current previews use a 1200 × 800 layout rendered at 2400 × 1600 pixels. Capture the application surface before any desktop overlays are added. Check the original images at full size for readable labels, stray pointers and hover effects. Verify the README, website, social preview metadata and release notes all reference the new images.

## Signing

Example signing commands for this release follow. Never place a private key or its passphrase in this repository.

```powershell
git tag -s v0.1.0 -m "Tree 0.1.0"
git verify-tag v0.1.0
gpg --armor --detach-sign --output dist/SHA256SUMS.asc dist/SHA256SUMS
gpg --verify dist/SHA256SUMS.asc dist/SHA256SUMS
```

Use a fresh signature after every rebuild. The checksum list includes the extracted executable as well as both distribution packages. Windows Authenticode signing is separate.
