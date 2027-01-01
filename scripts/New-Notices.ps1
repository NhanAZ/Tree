# Collect the license information actually shipped by the locked Windows crates.
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'cargo metadata failed' }
$crates = ($metadata | ConvertFrom-Json).packages | Where-Object source | Sort-Object name, version
$groups = [ordered]@{}
$lines = [Collections.Generic.List[string]]::new()
$lines.Add('Tree | Third-party Rust packages')
$lines.Add('This inventory includes build and test dependencies. Crates retain their original licenses.')
$lines.Add('See licenses/LICENSE-APACHE and licenses/LICENSE-LUCIDE for additional notices.')
$lines.Add('')
foreach ($crate in $crates) {
    $id = "$($crate.name) $($crate.version)"
    $directory = Split-Path $crate.manifest_path
    $licenses = Get-ChildItem -LiteralPath $directory -File | Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT)([-._].*)?$' | Sort-Object Name
    $lines.Add("$id | $($crate.license) | https://crates.io/crates/$($crate.name)/$($crate.version)")
    if (!$licenses) { $lines.Add("  $($crate.authors -join ', ')") }
    foreach ($file in $licenses) {
        $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
        if (!$groups.Contains($hash)) {
            $groups[$hash] = @{ File = $file.FullName; Ids = [Collections.Generic.List[string]]::new() }
        }
        $groups[$hash].Ids.Add("$id ($($file.Name))")
    }
}
foreach ($group in $groups.Values) {
    $lines.Add('')
    $lines.Add(('=' * 72))
    $lines.Add(($group.Ids -join ', '))
    $lines.Add('')
    $lines.Add([IO.File]::ReadAllText($group.File).TrimEnd())
}
[IO.File]::WriteAllLines($Destination, $lines, [Text.UTF8Encoding]::new($false))
