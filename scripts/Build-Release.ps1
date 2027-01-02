# Run in a Visual Studio developer PowerShell session with the Windows SDK.
param([string]$MakeNsis = 'makensis.exe', [string]$OutputDirectory = 'dist')
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target\public'
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=/home/builder" + [char]31 + "--remap-path-prefix=$PWD=/src/tree"
# Use release-mode assertions for native C dependencies built by cc-rs.
$env:CFLAGS_x86_64_pc_windows_msvc = '/DNDEBUG'
cargo build --release --locked
if ($LASTEXITCODE) { throw 'Build failed' }
$app = Join-Path $env:CARGO_TARGET_DIR 'release\tree.exe'
$version = (Get-Item $app).VersionInfo.ProductVersion
$manifest = (Get-Content Cargo.toml | Select-String '^version = "([^"]+)"').Matches.Groups[1].Value
if (!$version -or $version -ne $manifest) { throw 'Update the Windows version resource to match Cargo.toml' }
$bundle = Join-Path $PWD 'target\bundle'
$dist = [IO.Path]::GetFullPath($OutputDirectory, $PWD.Path)
New-Item -ItemType Directory -Force -Path $bundle, $dist, "$bundle\licenses" | Out-Null
$files = @('GUIDE.md','SECURITY.md','LICENSE','NOTICE.md')
Copy-Item -LiteralPath $app -Destination "$bundle\tree.exe"
Copy-Item -LiteralPath $files -Destination $bundle
Copy-Item -LiteralPath 'licenses\LICENSE-APACHE','licenses\LICENSE-LUCIDE' -Destination "$bundle\licenses"
& "$PSScriptRoot\New-Notices.ps1" -Destination "$bundle\THIRD-PARTY-NOTICES.txt"
& $MakeNsis /V2 "/DAPPVERSION=$version" "/DDISTDIR=$dist" 'installer\Tree.nsi'
if ($LASTEXITCODE) { throw 'NSIS failed' }
$zip = "$dist\Tree-Portable-Windows-x64.zip"
$setup = "$dist\Tree-Setup-Windows-x64.exe"
# Package an explicit list so old build output cannot leak into a release.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stream = [IO.File]::Create($zip)
try {
    $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($name in $files + @('tree.exe','THIRD-PARTY-NOTICES.txt','licenses/LICENSE-APACHE','licenses/LICENSE-LUCIDE')) {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, (Join-Path $bundle $name), $name) | Out-Null
        }
    } finally { $archive.Dispose() }
} finally { $stream.Dispose() }
$checksums = foreach ($file in $setup,$zip,$app) {
    $digest = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $(Split-Path $file -Leaf)"
}
[IO.File]::WriteAllText("$dist\SHA256SUMS", ($checksums -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
$checksums
