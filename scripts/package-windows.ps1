#Requires -Version 5.1
# Run on Windows x64 with Python 3. Set VERGE_BIN to package prebuilt files without Cargo.
# VERGE_MIHOMO must point to an uncompressed local x64 Mihomo executable.
[CmdletBinding()]
param(
    [string]$VergeBin = $env:VERGE_BIN,
    [string]$Mihomo = $env:VERGE_MIHOMO,
    [string]$OutDir = $env:OUT_DIR
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or -not [Environment]::Is64BitOperatingSystem) {
    throw 'Use 64-bit Windows to package Clash Verge Slint.'
}

function Resolve-X64Executable {
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Missing executable: $Path"
    }
    $file = (Resolve-Path -LiteralPath $Path).ProviderPath
    # Check PE/COFF without launching either input binary.
    $reader = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($file))
    try {
        if ($reader.BaseStream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5A4D) {
            throw "Expected a Windows executable: $file"
        }
        $reader.BaseStream.Position = 0x3C
        $offset = $reader.ReadUInt32()
        if ($offset -gt ($reader.BaseStream.Length - 26)) {
            throw "Invalid PE header: $file"
        }
        $reader.BaseStream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x00004550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw "Expected a Windows x64 executable: $file"
        }
        $reader.BaseStream.Position = $offset + 24
        if ($reader.ReadUInt16() -ne 0x020B) {
            throw "Expected PE32+ format: $file"
        }
    } finally {
        $reader.Dispose()
    }
    return $file
}

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $root 'dist'
}
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
$destination = Join-Path $OutDir 'Clash Verge Slint'
if (Test-Path -LiteralPath $destination) {
    throw "$destination exists. Choose another OUT_DIR."
}
if ([string]::IsNullOrWhiteSpace($Mihomo)) {
    throw 'Set VERGE_MIHOMO to the path of a local x64 Mihomo executable.'
}
$core = Resolve-X64Executable -Path $Mihomo

if ([string]::IsNullOrWhiteSpace($VergeBin)) {
    $target = $env:CARGO_TARGET_DIR
    if ([string]::IsNullOrWhiteSpace($target)) {
        $target = Join-Path $root 'target'
    }
    $target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($target)
    Push-Location -LiteralPath $root
    try {
        & cargo build --release --locked --target-dir $target
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed (exit code $LASTEXITCODE)."
        }
    } finally {
        Pop-Location
    }
    if ($env:CARGO_BUILD_TARGET) {
        $target = Join-Path $target $env:CARGO_BUILD_TARGET
    }
    $VergeBin = Join-Path $target 'release\verge-slint.exe'
}
$binary = Resolve-X64Executable -Path $VergeBin

[void][System.IO.Directory]::CreateDirectory($OutDir)
$stage = Join-Path $OutDir ('.verge-slint-' + [Guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($stage)
try {
    & python (Join-Path $root 'extension\package.py') --bundle (Join-Path $stage 'extensions')
    if ($LASTEXITCODE -ne 0) {
        throw "Browser extension packaging failed (exit code $LASTEXITCODE)."
    }
    Copy-Item -LiteralPath $binary -Destination (Join-Path $stage 'verge-slint.exe')
    Copy-Item -LiteralPath $core -Destination (Join-Path $stage 'verge-mihomo.exe')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $stage
    $readme = Join-Path $root 'README.md'
    if (Test-Path -LiteralPath $readme -PathType Leaf) {
        Copy-Item -LiteralPath $readme -Destination $stage
        Copy-Item -LiteralPath (Join-Path $root 'README.zh-CN.md') -Destination $stage
    }
    [System.IO.Directory]::Move($stage, $destination)
} finally {
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Force -Recurse
    }
}
Write-Output $destination
