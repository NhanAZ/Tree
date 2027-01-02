# Contributing to Tree

## Build on Windows

Use Windows x64, Rust 1.99 or newer with the MSVC target, Visual Studio C++ Build Tools and a Windows SDK containing `rc.exe` and `fxc.exe`. Run the following in a developer PowerShell session.

```powershell
cargo build --locked --release
.\target\release\tree.exe ".\src"
```

If GPUI cannot find the shader compiler, set `GPUI_FXC_PATH` to the absolute path of the SDK's x64 `fxc.exe`. Use the release profile when comparing scan times.

## Check a change

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets --release -- -D warnings
cargo test --locked --release
```

Default tests use synthetic volumes and temporary folders. The optional Recycle Bin test sends a single disposable test file to Windows Shell. The benchmark reads a location you specify and creates a temporary snapshot for ordinary directory scans.

```powershell
cargo test --release --locked recycle_test_file -- --ignored
$env:TREE_BENCH_ROOT = "C:\Projects"
cargo test --release --locked measure_scan -- --ignored --nocapture
```

Set `$env:TREE_BENCH_PREVIEW = "1"` before running `measure_scan` to time the first partial directory result on a large drive. Run `cargo test --release --locked real_ntfs_reload -- --ignored --nocapture` from a regular Windows account with a temporary directory on a journaled NTFS volume to exercise journal recovery on disposable files. For a strict MFT benchmark use an elevated developer session, a whole NTFS drive and `$env:TREE_BENCH_MFT = "1"`. See [measurement notes](BENCHMARK.md). Regenerate the Windows icon after changing Tree Palm with `cargo run --release --locked --example icon`.

## Pull requests

Keep changes focused and sign each commit with `git commit -S`. Include the Windows version, scan method and steps to reproduce the issue. Use synthetic filenames in screenshots. Add regression tests for indexing and deletion changes. Report vulnerabilities [privately](SECURITY.md).

Maintainers can follow the [release checklist](RELEASING.md).
