# Run with -WhatIf to encode and validate without replacing the icon.
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Source = "$PSScriptRoot/../assets/lemon.png",
    [string]$Output = "$PSScriptRoot/../assets/lemon.ico"
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$sourceImage = [Drawing.Bitmap]::new((Resolve-Path -LiteralPath $Source).Path)
$stream = [IO.MemoryStream]::new()
$writer = [IO.BinaryWriter]::new($stream)
try {
    $sizes = 16, 20, 24, 32, 40, 48, 64, 96, 128, 256
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    foreach ($n in $sizes) {
        $bitmap = [Drawing.Bitmap]::new($n, $n, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $g = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $g.InterpolationMode = 'HighQualityBicubic'
            $g.PixelOffsetMode = 'HighQuality'
            # Keep the original lemon artwork intact on a solid white tile.
            $g.Clear([Drawing.Color]::White)
            $g.CompositingMode = 'SourceOver'
            $scale = $n / [Math]::Max($sourceImage.Width, $sourceImage.Height)
            $w = $sourceImage.Width * $scale
            $h = $sourceImage.Height * $scale
            $g.DrawImage($sourceImage, [Drawing.RectangleF]::new(($n-$w)/2, ($n-$h)/2, $w, $h))
            $stream.Position = $offset
            $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
            $length = $stream.Position - $offset
        } finally {
            $g.Dispose()
            $bitmap.Dispose()
        }
        # A zero width or height byte represents 256 pixels in an ICO directory.
        $stream.Position = 6 + 16 * [Array]::IndexOf($sizes, $n)
        $writer.Write([byte[]]@(($n % 256), ($n % 256), 0, 0))
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([uint32]$length)
        $writer.Write([uint32]$offset)
        $offset += $length
    }
    $stream.Position = 0
    $check = [Drawing.Icon]::new($stream, 32, 32)
    $check.Dispose()
    if ($PSCmdlet.ShouldProcess($dest, "Write $($sizes.Count) icon sizes")) {
        [IO.File]::WriteAllBytes($dest, $stream.ToArray())
    }
} finally {
    $writer.Dispose()
    $sourceImage.Dispose()
}
