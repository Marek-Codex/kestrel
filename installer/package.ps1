[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Version = "1.4.0"
$StageRoot = Join-Path $Root "dist\stage"
$AppStage = Join-Path $StageRoot "kestrel"
$AppWarudo = Join-Path $AppStage "integrations\warudo"
$SdkStage = Join-Path $StageRoot "kestrel-sdk"
$SdkWarudo = Join-Path $SdkStage "integrations\warudo"
$SdkBin = Join-Path $SdkStage "bin"
$SdkInclude = Join-Path $SdkStage "include"
$SdkLib = Join-Path $SdkStage "lib"
$SdkCmake = Join-Path $SdkStage "cmake"
$SdkBindingsCs = Join-Path $SdkStage "bindings\csharp"
$SdkBindingsPy = Join-Path $SdkStage "bindings\python"
$SdkDocs = Join-Path $SdkStage "docs"
$SdkExamples = Join-Path $SdkStage "examples"
$SdkScripts = Join-Path $SdkStage "scripts"
$DistDir = Join-Path $Root "dist"
$ReleaseDir = Join-Path $Root "target\x86_64-pc-windows-msvc\release"

if (-not $SkipBuild) {
    Write-Host "==> Building Kestrel release binaries..."
    & (Join-Path $Root "scripts\build.ps1")
    if ($LASTEXITCODE -ne 0) { throw "Release build failed" }
}

foreach ($req in @("kestrel.exe", "kestrel-cli.exe", "kestrel.dll")) {
    $p = Join-Path $ReleaseDir $req
    if (-not (Test-Path $p)) { throw "Missing required release binary: $p" }
}

Write-Host "==> Staging app and SDK layouts..."
if (Test-Path $StageRoot) { Remove-Item -Recurse -Force $StageRoot }
if (Test-Path $DistDir) {
    Get-ChildItem -Path $DistDir -File | Where-Object { $_.Extension -in ".zip", ".exe" -or $_.Name -eq "SHA256SUMS.txt" } | Remove-Item -Force
}
New-Item -ItemType Directory -Force -Path $AppStage, $AppWarudo, $SdkBin, $SdkInclude, $SdkCmake, $SdkBindingsCs, $SdkBindingsPy, $SdkDocs, $SdkExamples, $SdkScripts, $SdkWarudo | Out-Null

# Portable app payload
Copy-Item (Join-Path $ReleaseDir "kestrel.exe") (Join-Path $AppStage "kestrel.exe") -Force
Copy-Item (Join-Path $ReleaseDir "kestrel-cli.exe") (Join-Path $AppStage "kestrel-cli.exe") -Force
Copy-Item (Join-Path $ReleaseDir "kestrel.dll") (Join-Path $AppStage "kestrel.dll") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $AppStage "LICENSE") -Force
Copy-Item (Join-Path $Root "README.md") (Join-Path $AppStage "README.md") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $StageRoot "LICENSE") -Force
Copy-Item (Join-Path $Root "integrations\warudo\KestrelWarudoPlugin.cs") $AppWarudo -Force
Copy-Item (Join-Path $Root "integrations\warudo\install-warudo-plugin.ps1") $AppWarudo -Force
Copy-Item (Join-Path $Root "integrations\warudo\README.md") $AppWarudo -Force

# SDK payload
Copy-Item (Join-Path $ReleaseDir "kestrel.dll") (Join-Path $SdkBin "kestrel.dll") -Force
Copy-Item (Join-Path $ReleaseDir "kestrel-cli.exe") (Join-Path $SdkBin "kestrel-cli.exe") -Force
Copy-Item (Join-Path $ReleaseDir "kestrel.exe") (Join-Path $SdkBin "kestrel.exe") -Force
Copy-Item (Join-Path $Root "include\kestrel.h") (Join-Path $SdkInclude "kestrel.h") -Force
Copy-Item (Join-Path $Root "include\kestrel.hpp") (Join-Path $SdkInclude "kestrel.hpp") -Force
Copy-Item (Join-Path $Root "cmake\KestrelConfig.cmake") (Join-Path $SdkCmake "KestrelConfig.cmake") -Force
Copy-Item (Join-Path $Root "bindings\csharp\Kestrel.cs") (Join-Path $SdkBindingsCs "Kestrel.cs") -Force
Copy-Item (Join-Path $Root "bindings\csharp\PlexusForge.Kestrel.csproj") (Join-Path $SdkBindingsCs "PlexusForge.Kestrel.csproj") -Force
Copy-Item (Join-Path $Root "bindings\python\kestrel.py") (Join-Path $SdkBindingsPy "kestrel.py") -Force
Copy-Item (Join-Path $Root "bindings\python\pyproject.toml") (Join-Path $SdkBindingsPy "pyproject.toml") -Force
Copy-Item (Join-Path $Root "docs\PROTOCOL.md") (Join-Path $SdkDocs "PROTOCOL.md") -Force
Copy-Item (Join-Path $Root "docs\INTEGRATION.md") (Join-Path $SdkDocs "INTEGRATION.md") -Force
Copy-Item (Join-Path $Root "docs\MODELS.md") (Join-Path $SdkDocs "MODELS.md") -Force
Copy-Item (Join-Path $Root "examples\*") $SdkExamples -Force
Copy-Item (Join-Path $Root "integrations\warudo\KestrelWarudoPlugin.cs") $SdkWarudo -Force
Copy-Item (Join-Path $Root "integrations\warudo\install-warudo-plugin.ps1") $SdkWarudo -Force
Copy-Item (Join-Path $Root "integrations\warudo\README.md") $SdkWarudo -Force
Copy-Item (Join-Path $Root "scripts\export-gnm-onnx.py") (Join-Path $SdkScripts "export-gnm-onnx.py") -Force
Copy-Item (Join-Path $Root "CHANGELOG.md") (Join-Path $SdkStage "CHANGELOG.md") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $SdkStage "LICENSE") -Force

$ImplibPath = Join-Path $ReleaseDir "kestrel.dll.lib"
if (Test-Path $ImplibPath) {
    New-Item -ItemType Directory -Force -Path $SdkLib | Out-Null
    Copy-Item $ImplibPath (Join-Path $SdkLib "kestrel.dll.lib") -Force
}

Write-Host "==> Auditing PE exports and imports..."
$Dumpbin = Get-ChildItem "C:\Program Files\Microsoft Visual Studio" -Recurse -Filter "dumpbin.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "Hostx64\\x64\\dumpbin\.exe$" } |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $Dumpbin) {
    $Dumpbin = Get-ChildItem "C:\Program Files (x86)\Microsoft Visual Studio" -Recurse -Filter "dumpbin.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "Hostx64\\x64\\dumpbin\.exe$" } |
        Select-Object -First 1 -ExpandProperty FullName
}

if ($Dumpbin) {
    $DllPath = Join-Path $SdkBin "kestrel.dll"
    $Exports = & $Dumpbin /NOLOGO /EXPORTS $DllPath
    $RequiredExports = @(
        "kestrel_version",
        "kestrel_now_ns",
        "kestrel_arkit_name",
        "kestrel_openxr_name",
        "kestrel_vrm_name",
        "kestrel_free_string",
        "kestrel_subscriber_create",
        "kestrel_subscriber_poll",
        "kestrel_subscriber_destroy",
        "kestrel_publisher_create",
        "kestrel_publisher_submit",
        "kestrel_publisher_destroy",
        "kestrel_signal_create",
        "kestrel_signal_set_config_json",
        "kestrel_signal_recenter",
        "kestrel_signal_process",
        "kestrel_signal_destroy",
        "kestrel_list_cameras_json",
        "kestrel_runtime_info_json"
    )
    foreach ($sym in $RequiredExports) {
        if (-not ($Exports | Select-String -SimpleMatch $sym)) {
            throw "Missing required export in kestrel.dll: $sym"
        }
    }
    Write-Host "    Verified $($RequiredExports.Count)/$($RequiredExports.Count) required exports in kestrel.dll."

    $Forbidden = @(
        "VCRUNTIME140D.dll",
        "ucrtbased.dll",
        "Qt6Core.dll",
        "Qt6Gui.dll",
        "Qt6Widgets.dll",
        "Qt6Svg.dll",
        "onnxruntime.dll"
    )
    foreach ($binName in @("kestrel.dll", "kestrel-cli.exe", "kestrel.exe")) {
        $binPath = Join-Path $SdkBin $binName
        $Imports = & $Dumpbin /NOLOGO /DEPENDENTS $binPath
        foreach ($bad in $Forbidden) {
            if ($Imports | Select-String -SimpleMatch $bad) {
                throw "Forbidden hard DLL dependency '$bad' found in $binName"
            }
        }
    }
    Write-Host "    Verified 0 forbidden hard DLL imports (Qt6 / Debug CRT / onnxruntime.dll)."
} else {
    Write-Warning "dumpbin.exe not found; skipping PE export/import audit."
}

Write-Host "==> Creating portable app zip..."
$AppZip = Join-Path $DistDir "kestrel-$Version-windows-x64.zip"
Compress-Archive -Path $AppStage -DestinationPath $AppZip -CompressionLevel Optimal

Write-Host "==> Creating SDK zip..."
$SdkZip = Join-Path $DistDir "kestrel-sdk-$Version-windows-x64.zip"
Compress-Archive -Path $SdkStage -DestinationPath $SdkZip -CompressionLevel Optimal

Write-Host "==> Compiling Inno Setup 6 installer..."
$Iscc = @(
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) { throw "Inno Setup 6 (ISCC.exe) not found" }

& $Iscc "/DAppVersion=$Version" "/DStageRoot=$StageRoot" "/DOutputDir=$DistDir" (Join-Path $PSScriptRoot "kestrel.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }

if (Test-Path $StageRoot) { Remove-Item -Recurse -Force $StageRoot }

Write-Host "==> Writing SHA256SUMS.txt..."
$InstallerPath = Join-Path $DistDir "kestrel-$Version-windows-x64-installer.exe"
$Sums = @($AppZip, $SdkZip, $InstallerPath) | ForEach-Object {
    $h = (Get-FileHash -Algorithm SHA256 $_).Hash.ToLowerInvariant()
    "$h  $(Split-Path -Leaf $_)"
}
Set-Content -Path (Join-Path $DistDir "SHA256SUMS.txt") -Value $Sums -Encoding ASCII

Write-Host "==> Packaging complete:"
Get-ChildItem $DistDir -File | ForEach-Object { Write-Host ("    {0} ({1:N0} bytes)" -f $_.Name, $_.Length) }
