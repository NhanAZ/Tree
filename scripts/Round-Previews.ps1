# Apply a subtle, antialiased transparent corner mask to the preview PNGs.
# Run on Windows after replacing the previews with freshly rendered images.
param([ValidateRange(1, 100)][int]$Radius = 24)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$directory = Join-Path (Split-Path $PSScriptRoot) 'docs\images'
$names = @('treemap.png', 'treemap-dark.png', 'tree-view.png', 'tree-view-dark.png')

foreach ($name in $names) {
    $path = Join-Path $directory $name
    $source = [System.Drawing.Bitmap]::new($path)
    try {
        $image = [System.Drawing.Bitmap]::new($source.Width, $source.Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $graphics = [System.Drawing.Graphics]::FromImage($image)
        try {
            $graphics.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
            $graphics.DrawImageUnscaled($source, 0, 0)
        } finally { $graphics.Dispose() }
    } finally { $source.Dispose() }

    try {
        $r = [Math]::Min($Radius, [int]([Math]::Min($image.Width, $image.Height) / 2))
        for ($y = 0; $y -lt $r; $y++) {
            for ($x = 0; $x -lt $r; $x++) {
                $inside = 0
                for ($sy = 0; $sy -lt 8; $sy++) {
                    for ($sx = 0; $sx -lt 8; $sx++) {
                        $dx = $r - ($x + ($sx + 0.5) / 8)
                        $dy = $r - ($y + ($sy + 0.5) / 8)
                        if ($dx * $dx + $dy * $dy -le $r * $r) { $inside++ }
                    }
                }
                if ($inside -eq 64) { continue }
                foreach ($point in @(
                    @($x, $y), @(($image.Width - 1 - $x), $y),
                    @($x, ($image.Height - 1 - $y)), @(($image.Width - 1 - $x), ($image.Height - 1 - $y))
                )) {
                    $pixel = $image.GetPixel($point[0], $point[1])
                    $alpha = [Math]::Min([int]$pixel.A, [int][Math]::Round(255 * $inside / 64))
                    $image.SetPixel($point[0], $point[1], [System.Drawing.Color]::FromArgb($alpha, $pixel.R, $pixel.G, $pixel.B))
                }
            }
        }
        $temporary = "$path.tmp"
        $image.Save($temporary, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally { $image.Dispose() }
    Move-Item -LiteralPath $temporary -Destination $path -Force
}
