# Rebuild the bilingual operator references from the offscreen console gallery.
# Inputs are the app's own 1340 x 810 synthetic frames, never a user's show.
param(
    [Parameter(Mandatory)][string]$Gallery,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$repo = Split-Path -Parent $PSScriptRoot
$version = (Select-String -LiteralPath "$repo\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (!$version) { throw 'Missing version' }
$destinationPath = (New-Item -ItemType Directory -Force -Path $Destination).FullName
function Write-ReferenceLabel([string]$Value, [int]$X, [int]$Y, [int]$Size, [int]$Width, [string]$Color = '#e8edf2', [switch]$Bold) {
    $style = if ($Bold) { 'Bold' } else { 'Regular' }
    $font = [Drawing.Font]::new($fontName, $Size, [Drawing.FontStyle]$style, [Drawing.GraphicsUnit]::Pixel)
    $brush = [Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml($Color))
    try {
        $length = $graphics.MeasureString($Value,$font).Width
        if ($length -gt $Width) { throw "Label exceeds available width ($length > $Width) $Value" }
        $graphics.DrawString($Value,$font,$brush,$X,$Y)
    } finally {
        $font.Dispose()
        $brush.Dispose()
    }
}
function Write-ReferenceRegion([string]$Frame,[int]$Left,[int]$Top,[int]$Width,[int]$Height,[int]$X,[int]$Y) {
    $inputPath = Join-Path $source "$Frame.png"
    $bitmap = [Drawing.Bitmap]::new($inputPath)
    try {
        if ($bitmap.Width -ne 1340 -or $bitmap.Height -ne 810) {throw "Use 1340 x 810 console frames for $Frame"}
        $to = [Drawing.Rectangle]::new($X,$Y,[int]($Width * 1.5),[int]($Height * 1.5))
        $graphics.DrawImage($bitmap,$to,$Left,$Top,$Width,$Height,[Drawing.GraphicsUnit]::Pixel)
    } finally { $bitmap.Dispose() }
}
function Get-ReferenceText([string]$Chinese,[string]$English) {
    if ($zh) { return $Chinese }
    return $English
}
foreach ($language in @('zh','en')) {
    $zh = $language -eq 'zh'
    $fontName = Get-ReferenceText 'Microsoft YaHei UI' 'Segoe UI'
    $source = Join-Path $Gallery (Get-ReferenceText 'studio' 'english')
    $output = Join-Path $destinationPath "controls-$language.png"
    if (Test-Path -LiteralPath $output) { throw 'Generate into a fresh folder and review before replacing the reference' }
    $sheet = [Drawing.Bitmap]::new(1840,1220)
    $graphics = [Drawing.Graphics]::FromImage($sheet)
    $line = [Drawing.Pen]::new([Drawing.ColorTranslator]::FromHtml('#34383d'),1)
    try {
        $graphics.Clear([Drawing.ColorTranslator]::FromHtml('#121416'))
        $graphics.TextRenderingHint = 'AntiAliasGridFit'
        $graphics.InterpolationMode = 'HighQualityBicubic'
        $graphics.PixelOffsetMode = 'Half'
        $light = '#a4d5fb'
        $dim = '#bbc4ce'
        Write-ReferenceLabel "V-Rust   /   $version" 46 36 23 390 $light -Bold
        Write-ReferenceLabel (Get-ReferenceText '导播按键速查' 'Operator reference') 46 76 40 620 -Bold
        Write-ReferenceLabel (Get-ReferenceText 'F8   执行      F9   切换      F10   淡化      F11   冻结      F12   应急' 'F8   GO      F9   Cut      F10   Fade      F11   Freeze      F12   Panic') 967 82 24 830
        $graphics.DrawLine($line,50,157,1790,157)
        Write-ReferenceLabel (Get-ReferenceText '输出与应急' 'Output and panic') 46 183 27 500 -Bold
        Write-ReferenceLabel (Get-ReferenceText '按钮开关输出，箭头选择屏幕' 'Button toggles output. Arrow selects a screen.') 440 189 19 504 $dim
        $rows = @(
            @('console','就绪','Ready'), @('output-hover','悬停输出','Hover output'),
            @('picker-hover','悬停选屏','Hover picker'), @('black-down','按住黑场','Press black'),
            @('pgm-route','节目输出','Program'), @('pvw-route','预监输出','Preview'),
            @('check-route','屏幕待确认','Check screen'), @('black-active','黑场已开启','Black on'),
            @('mute-active','主静音已开启','Master muted'), @('locked','应急锁定','Panic latched')
        )
        $y=245
        foreach ($row in $rows) {
            Write-ReferenceLabel (Get-ReferenceText $row[1] $row[2]) 46 ($y+10) 20 174 $dim
            Write-ReferenceRegion $row[0] 852 0 488 34 225 $y
            $graphics.DrawLine($line,50,($y+61),957,($y+61))
            $y+=72
        }
        Write-ReferenceLabel (Get-ReferenceText '转场' 'Transitions') 1030 183 27 375 -Bold
        Write-ReferenceLabel (Get-ReferenceText 'Esc 取消手动转场' 'Esc cancels a manual transition') 1455 189 19 336 $dim
        $x=1035
        foreach ($column in @(@('console','就绪','Ready'),@('manual-half','手动 50%','Manual 50%'),@('locked','应急锁定','Panic latched'))) {
            Write-ReferenceRegion $column[0] 596 35 149 425 $x 245
            Write-ReferenceLabel (Get-ReferenceText $column[1] $column[2]) $x 906 20 226 $dim
            $x+=265
        }
        $graphics.DrawLine($line,50,985,1790,985)
        Write-ReferenceLabel (Get-ReferenceText '文件与工程' 'Files and projects') 46 1009 23 550 $light -Bold
        Write-ReferenceLabel (Get-ReferenceText 'Ctrl + O   添加素材或打开一个 .vrust' 'Ctrl + O   Add media or open one .vrust') 46 1050 20 555
        Write-ReferenceLabel (Get-ReferenceText 'Ctrl + S   保存      Ctrl + Shift + S   另存为' 'Ctrl + S   Save      Ctrl + Shift + S   Save as') 46 1087 20 555
        Write-ReferenceLabel (Get-ReferenceText '视图与素材' 'View and media') 654 1009 23 470 $light -Bold
        Write-ReferenceLabel (Get-ReferenceText '视图   调音台、检查器与彩排检查' 'View   Mixer, inspector and preflight') 654 1050 20 540
        Write-ReferenceLabel (Get-ReferenceText '双击素材调整输入设置' 'Double-click a card for input settings') 654 1087 20 540
        Write-ReferenceLabel (Get-ReferenceText '播出保护' 'On-air safety') 1250 1009 23 480 '#ffaca5' -Bold
        Write-ReferenceLabel (Get-ReferenceText 'F12   应急黑场并锁住主静音' 'F12   Latch black and master mute') 1250 1050 20 550
        Write-ReferenceLabel (Get-ReferenceText '确认恢复后保留先前手动黑场或静音' 'Recovery preserves prior manual black or mute') 1250 1087 20 550
        Write-ReferenceLabel (Get-ReferenceText '输出状态为模拟画面。演出前请核对实际大屏、应急切黑和现场扬声器。' 'Output states are simulated. Check the real display, panic blackout and speakers before the show.') 46 1161 19 1710 $dim
        $sheet.Save($output, [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $line.Dispose()
        $graphics.Dispose()
        $sheet.Dispose()
    }
}
