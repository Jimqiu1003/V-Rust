# Check the same relative links in the checkout and both unzipped packages.
param([string]$Root = (Split-Path -Parent $PSScriptRoot))
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$rootPath = (Resolve-Path -LiteralPath $Root).Path
$version = (Select-String -Path "$repo\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (!$version -or !(Select-String -Path "$repo\Cargo.lock" -Pattern '^name = "v-rust"$' -Context 0,1 |
        Where-Object { $_.Context.PostContext[0] -eq "version = `"$version`"" })) {
    throw 'Cargo.toml and Cargo.lock versions must match'
}
$release = "docs/releases/$version.md"
$required = @('README.md', 'README.en.md', 'CONTRIBUTING.md', 'SECURITY.md', 'CHANGELOG.md',
    'docs/OPERATOR.md', 'docs/PRESENTATIONS.md', 'docs/COMPARISON.md', 'docs/TESTING.md',
    'docs/assets/banner.svg', 'docs/assets/screenshot.png', 'docs/assets/console-en.png',
    'docs/assets/controls-zh.png', 'docs/assets/controls-en.png', $release)
foreach ($name in $required) {
    if ((Get-Item -LiteralPath (Join-Path $rootPath $name)).Length -eq 0) { throw "Empty file: $name" }
}
foreach ($name in @('README.md', 'README.en.md', 'docs/OPERATOR.md', 'docs/assets/banner.svg', $release)) {
    $source = [IO.File]::ReadAllText((Join-Path $rootPath $name))
    if (!$source.Contains($version)) { throw "Missing $version in $name" }
    if ($name -like 'README*') {
        foreach ($suffix in 'win64.zip','win64-lite.zip','Setup-x64.exe','SHA256SUMS.txt') {
            $asset = "/releases/download/v$version/V-Rust-$version-$suffix"
            if (!$source.Contains($asset)) { throw "Missing $asset in $name" }
        }
    }
}
$history = Select-String -Path "$rootPath\CHANGELOG.md" -Pattern '^## ' | Select-Object -First 1
if (!$history -or !$history.Line.StartsWith("## $version ")) { throw 'Changelog heading is out of date' }
$docs = @(Get-ChildItem -LiteralPath $rootPath -File -Filter '*.md')
$docs += @(Get-ChildItem -LiteralPath "$rootPath\docs" -File -Filter '*.md' -Recurse)
$count = 0
foreach ($item in $docs) {
    $source = [IO.File]::ReadAllText($item.FullName)
    foreach ($link in [regex]::Matches($source, '(?:\]\(|\bsrc=")([^)"\s]+)')) {
        $url = $link.Groups[1].Value
        if ($url -match '^(https?://|mailto:)') { continue }
        $parts = $url.Split('#',2)
        $rel = [uri]::UnescapeDataString($parts[0])
        $file = if ($rel) { [IO.Path]::GetFullPath((Join-Path $item.DirectoryName $rel)) } else { $item.FullName }
        if (!$file.StartsWith("$rootPath\",[StringComparison]::OrdinalIgnoreCase) -or
            !(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Broken link in $($item.Name): $url" }
        if ($parts.Count -eq 2 -and $parts[1] -and $file.EndsWith('.md')) {
            $anchor = [uri]::UnescapeDataString($parts[1])
            $headings = Get-Content -LiteralPath $file -Encoding UTF8 | Where-Object { $_ -match '^#+ ' } |
                ForEach-Object { (($_ -replace '^#+ ','').Trim().ToLowerInvariant() -replace '[^\p{L}\p{N} _-]','') -replace ' ','-' }
            if ($anchor -notin $headings) { throw "Broken heading in $($item.Name): $url" }
        }
        $count++
    }
}
Write-Host "$version docs: $($docs.Count) Markdown files and $count relative links verified."
