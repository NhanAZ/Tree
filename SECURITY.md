# Security

## Verify a release

Use the [official releases](https://github.com/NhanAZ/Tree/releases) from NhanAZ/Tree. Download the package you want, `SHA256SUMS` and `SHA256SUMS.asc` from the same release.

Compare the SHA-256 digest of your download with the corresponding line in `SHA256SUMS`.

```powershell
Get-FileHash .\Tree-Setup-Windows-x64.exe -Algorithm SHA256
Get-Content .\SHA256SUMS
```

To authenticate the checksum list, use GnuPG and the [maintainer's public key](https://github.com/NhanAZ.gpg). Check the fingerprint independently before trusting the key.

```powershell
Invoke-WebRequest https://github.com/NhanAZ.gpg -OutFile NhanAZ.gpg
gpg --show-keys --fingerprint NhanAZ.gpg
gpg --import NhanAZ.gpg
gpg --verify SHA256SUMS.asc SHA256SUMS
```

The OpenPGP signing fingerprint for v0.1.0 and v0.2.0 is `90E4 A7A4 86A5 26C9 64C9 9857 20B7 4349 E165 5484`. Git commits, version tags and the checksum list are signed with OpenPGP. Neither release includes Authenticode signatures for the Windows executables. A matching digest and a valid signature establish provenance, without guaranteeing software safety.

## File access

Run Tree with regular permissions whenever possible. Elevation applies to the entire process. Confirm the full path before deleting an item. A folder sent to the Recycle Bin may include files that appeared after scanning. Permanent deletion can leave a partially removed folder if interrupted.

Saved indexes can contain sensitive filenames. Avoid sharing index files, unredacted screenshots and home directory paths in public issues.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/NhanAZ/Tree/security/advisories/new). Include the Tree version, Windows version, scan method and a minimal reproduction with synthetic data. Security fixes target the latest release.
