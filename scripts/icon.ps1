# Windows PowerShell or pwsh -STA. Render the original vector at every shell size.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName WindowsBase, PresentationCore
$dir = Join-Path $PSScriptRoot '..\docs\assets'
[xml]$source = [IO.File]::ReadAllText("$dir\vrust.svg")
function Get-AppIconPng([int]$size) {
    $drawing = [Windows.Media.DrawingVisual]::new()
    $ctx = $drawing.RenderOpen()
    try {
        $scale = $size / 256.0
        $ctx.PushTransform([Windows.Media.ScaleTransform]::new($scale, $scale))
        foreach ($path in $source.svg.path) {
            $brush = [Windows.Media.SolidColorBrush]::new([Windows.Media.ColorConverter]::ConvertFromString($path.fill))
            $ctx.DrawGeometry($brush, $null, [Windows.Media.Geometry]::Parse($path.d))
        }
        $ctx.Pop()
    } finally { $ctx.Close() }
    $image = [Windows.Media.Imaging.RenderTargetBitmap]::new($size,$size,96,96,[Windows.Media.PixelFormats]::Pbgra32)
    $image.Render($drawing)
    $encoder = [Windows.Media.Imaging.PngBitmapEncoder]::new()
    $encoder.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($image))
    $buffer = [IO.MemoryStream]::new()
    try {
        $encoder.Save($buffer)
        return ,$buffer.ToArray()
    } finally { $buffer.Dispose() }
}

$sizes = @(16,20,24,32,40,48,64,96,128,256)
$images = foreach ($s in $sizes) { ,(Get-AppIconPng $s) }
$ico = [IO.BinaryWriter]::new([IO.File]::Create("$dir\vrust.ico"))
try {
    $ico.Write([uint32]65536)
    $ico.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    for ($i=0; $i -lt $sizes.Count; $i++) {
        $ico.Write([uint32](($sizes[$i]%256)*257))
        $ico.Write([uint16]1)
        $ico.Write([uint16]32)
        $ico.Write([int]$images[$i].Length)
        $ico.Write([int]$offset)
        $offset += $images[$i].Length
    }
    foreach ($bytes in $images) { $ico.Write([byte[]]$bytes) }
} finally { $ico.Dispose() }
[IO.File]::WriteAllBytes("$dir\vrust.png",$images[-1])
