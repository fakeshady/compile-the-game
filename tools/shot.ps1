# Renders `ce-game headless --ansi` output to a PNG, so agents can see the colours.
# Usage: ce-game headless --keys "..." --ansi 0 | Out-File x.txt -Encoding ascii; tools/shot.ps1 x.txt x.png
param([string]$In, [string]$Out)
Add-Type -AssemblyName System.Drawing
$cw = 10; $ch = 20; $fw = 80 * $cw; $fh = 24 * $ch
$bmp = New-Object System.Drawing.Bitmap $fw, $fh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.TextRenderingHint = 'AntiAliasGridFit'
$font = New-Object System.Drawing.Font 'Consolas', 15, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$fmt = [System.Drawing.StringFormat]::GenericTypographic
$rx = [regex]"\x1b\[(?:(38|48);2;(\d+);(\d+);(\d+)|0)m|([\x20-\x7e])"
$y = 0
foreach ($line in [IO.File]::ReadAllLines($In)) {
    $x = 0; $fg = [System.Drawing.Color]::White; $bg = [System.Drawing.Color]::Black
    foreach ($m in $rx.Matches($line)) {
        if ($m.Groups[5].Success) {
            $b = New-Object System.Drawing.SolidBrush $bg
            $g.FillRectangle($b, $x * $cw, $y * $ch, $cw, $ch); $b.Dispose()
            if ($m.Value -ne ' ') {
                $b = New-Object System.Drawing.SolidBrush $fg
                $g.DrawString($m.Value, $font, $b, [single]($x * $cw + 1), [single]($y * $ch + 1), $fmt); $b.Dispose()
            }
            $x++
        } elseif ($m.Groups[1].Success) {
            $c = [System.Drawing.Color]::FromArgb([int]$m.Groups[2].Value, [int]$m.Groups[3].Value, [int]$m.Groups[4].Value)
            if ($m.Groups[1].Value -eq '38') { $fg = $c } else { $bg = $c }
        }
    }
    $y++
}
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
