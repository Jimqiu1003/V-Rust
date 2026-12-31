# Read the actual import table, including delay-load dependencies.
param([Parameter(Mandatory)][string[]]$Binary, [switch]$CheckMediaImports)
$ErrorActionPreference = 'Stop'
$dump = (Get-Command dumpbin.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$dump) {
    $finder = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $dump = & $finder -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
}
if (!$dump) { throw 'MSVC x64 dumpbin is required for release verification' }
foreach ($file in $Binary) {
    $imports = & $dump /nologo /dependents $file
    if ($LASTEXITCODE -or !($imports -match '(?i)kernel32\.dll')) { throw "Cannot inspect $file" }
    $crt = $imports -match '(?i)^\s*(vcruntime|msvcp|msvcr|concrt|vcomp)\d+[^.]*\.dll\s*$'
    if ($crt) { throw "$file requires $crt. Use scripts/build-portable.ps1 or a standalone media runtime." }
    if ($CheckMediaImports) {
        $provided = @($Binary | ForEach-Object { Split-Path -Leaf $_ })
        foreach ($line in $imports) {
            if ($line -match '^\s*((?:av(?:codec|device|filter|format|util)|sw(?:resample|scale)|postproc)-\d+\.dll)\s*$' -and
                $Matches[1] -notin $provided) {
                throw "Incomplete offline media runtime. $file needs $($Matches[1])"
            }
        }
    }
}
