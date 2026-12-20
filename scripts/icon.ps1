# Rebuild the multiresolution Windows application mark.
Add-Type -AssemblyName System.Drawing
$dir = Join-Path $PSScriptRoot '..\docs\assets'
$img = [Drawing.Bitmap]::new(1024,1024)
$g = [Drawing.Graphics]::FromImage($img)
$g.SmoothingMode = 'AntiAlias'
$g.ScaleTransform(4,4)
$path = [Drawing.Drawing2D.GraphicsPath]::new()
$path.AddArc(6,6,108,108,180,90)
$path.AddArc(142,6,108,108,270,90)
$path.AddArc(142,142,108,108,0,90)
$path.AddArc(6,142,108,108,90,90)
$path.CloseFigure()
function New-Gradient($a,$b) {
    [Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.Rectangle]::new(0,0,256,256),[Drawing.ColorTranslator]::FromHtml($a),[Drawing.ColorTranslator]::FromHtml($b),65.0)
}
$g.FillPath((New-Gradient '#26385F' '#070F25'),$path)
$g.DrawPath([Drawing.Pen]::new([Drawing.Color]::FromArgb(80,194,216,255),2),$path)
function Add-Facet($brush,[int[]]$xy) {
    $points = for($i=0;$i -lt $xy.Length;$i+=2){[Drawing.Point]::new($xy[$i],$xy[$i+1])}
    $g.FillPolygon($brush,[Drawing.Point[]]$points)
}
Add-Facet (New-Gradient '#FFFFFF' '#C5DDFF') @(32,61,82,61,147,200,103,200)
Add-Facet (New-Gradient '#39F7EC' '#2468FA') @(103,200,171,61,222,61,150,200)
Add-Facet (New-Gradient '#FFCE64' '#FF5553') @(111,55,151,78,111,101)
$g.Dispose()
$sizes = @(16,20,24,32,40,48,64,96,128,256)
$ico = [IO.BinaryWriter]::new([IO.File]::Create("$dir\vrust.ico"))
$ico.Write([uint32]65536)
$ico.Write([uint16]$sizes.Count)
$offset = 6+16*$sizes.Count
$streams = foreach($s in $sizes){
    $bmp = [Drawing.Bitmap]::new($s,$s)
    $gr = [Drawing.Graphics]::FromImage($bmp)
    $gr.InterpolationMode = 'HighQualityBicubic'
    $gr.DrawImage($img,0,0,$s,$s)
    $gr.Dispose()
    $ms = [IO.MemoryStream]::new()
    $bmp.Save($ms,[Drawing.Imaging.ImageFormat]::Png)
    if($s -eq 256){[IO.File]::WriteAllBytes("$dir\vrust.png",$ms.ToArray())}
    $bmp.Dispose()
    $ico.Write([uint32](($s%256)*257))
    $ico.Write([uint16]1)
    $ico.Write([uint16]32)
    $ico.Write([int]$ms.Length)
    $ico.Write([int]$offset)
    $offset += $ms.Length
    $ms
}
foreach($ms in $streams){$ico.Write($ms.ToArray());$ms.Dispose()}
$ico.Dispose()
$img.Dispose()
