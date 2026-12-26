<#
.SYNOPSIS
    Format, lint, test, and build release artifacts for Kestrel (Windows x64 MSVC).
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$SkipLint
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + $env:PATH

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vsPath) { throw "Visual Studio Build Tools (VCTools) not found." }
$vsDevCmd = Join-Path $vsPath "Common7\Tools\VsDevCmd.bat"

if (-not $SkipLint) {
    Write-Host "[build] Running cargo fmt --check..."
    cmd /c "cd /d `"$RepoRoot`" && cargo fmt --all -- --check"
    if ($LASTEXITCODE -ne 0) { throw "cargo fmt check failed" }

    Write-Host "[build] Running cargo clippy (-D warnings)..."
    cmd /c "cd /d `"$RepoRoot`" && `"$vsDevCmd`" -arch=amd64 -host_arch=amd64 >nul && cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings"
    if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed" }
}

if (-not $SkipTests) {
    Write-Host "[build] Running Rust workspace tests..."
    cmd /c "cd /d `"$RepoRoot`" && `"$vsDevCmd`" -arch=amd64 -host_arch=amd64 >nul && cargo test --workspace --target x86_64-pc-windows-msvc"
    if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
}

Write-Host "[build] Building release SDK & CLI (kestrel.dll, kestrel-cli.exe)..."
cmd /c "cd /d `"$RepoRoot`" && `"$vsDevCmd`" -arch=amd64 -host_arch=amd64 >nul && cargo build -p kestrel-ffi -p kestrel-cli --target x86_64-pc-windows-msvc --release"
if ($LASTEXITCODE -ne 0) { throw "cargo build (ffi/cli) failed" }

# Build kestrel-app separately to avoid kestrel.pdb output filename collision with kestrel.dll.
Write-Host "[build] Building release desktop studio (kestrel.exe)..."
cmd /c "cd /d `"$RepoRoot`" && `"$vsDevCmd`" -arch=amd64 -host_arch=amd64 >nul && cargo build -p kestrel-app --target x86_64-pc-windows-msvc --release"
if ($LASTEXITCODE -ne 0) { throw "cargo build (kestrel-app) failed" }

$RelDir = Join-Path $RepoRoot "target\x86_64-pc-windows-msvc\release"
foreach ($name in @("kestrel.exe", "kestrel-cli.exe", "kestrel.dll")) {
    $p = Join-Path $RelDir $name
    if (-not (Test-Path $p)) { throw "Missing release artifact: $p" }
    $item = Get-Item $p
    Write-Host ("[build] OK -> {0} ({1:N0} bytes)" -f $item.Name, $item.Length)
}
