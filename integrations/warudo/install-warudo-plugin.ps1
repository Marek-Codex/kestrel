[CmdletBinding()]
param(
    [string]$WarudoPath = "",
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"

function Find-WarudoPath {
    param([string]$ExplicitPath)
    if (-not [string]::IsNullOrWhiteSpace($ExplicitPath)) {
        if (Test-Path (Join-Path $ExplicitPath "Warudo_Data\StreamingAssets")) {
            return (Resolve-Path $ExplicitPath).Path
        }
        throw "Provided WarudoPath does not contain Warudo_Data\StreamingAssets: $ExplicitPath"
    }

    $candidates = New-Object System.Collections.Generic.List[string]
    $steamRoots = New-Object System.Collections.Generic.List[string]

    foreach ($reg in @(
        @{ Path = "HKCU:\Software\Valve\Steam"; Name = "SteamPath" },
        @{ Path = "HKLM:\SOFTWARE\WOW6432Node\Valve\Steam"; Name = "InstallPath" },
        @{ Path = "HKLM:\SOFTWARE\Valve\Steam"; Name = "InstallPath" }
    )) {
        try {
            $val = (Get-ItemProperty -Path $reg.Path -Name $reg.Name -ErrorAction Stop).($reg.Name)
            if (-not [string]::IsNullOrWhiteSpace($val)) {
                $steamRoots.Add(($val -replace '/', '\'))
            }
        } catch {}
    }

    if (${env:ProgramFiles(x86)}) {
        $candidates.Add((Join-Path ${env:ProgramFiles(x86)} "Steam\steamapps\common\Warudo"))
    }
    if ($env:ProgramFiles) {
        $candidates.Add((Join-Path $env:ProgramFiles "Steam\steamapps\common\Warudo"))
    }

    foreach ($root in ($steamRoots | Select-Object -Unique)) {
        $candidates.Add((Join-Path $root "steamapps\common\Warudo"))
        $vdf = Join-Path $root "steamapps\libraryfolders.vdf"
        if (Test-Path $vdf) {
            $content = Get-Content -Path $vdf -Raw -ErrorAction SilentlyContinue
            if ($content) {
                foreach ($m in [regex]::Matches($content, '"path"\s+"([^"]+)"')) {
                    $lib = $m.Groups[1].Value -replace '\\\\', '\'
                    $candidates.Add((Join-Path $lib "steamapps\common\Warudo"))
                }
            }
        }
    }

    foreach ($cand in ($candidates | Select-Object -Unique)) {
        if (Test-Path (Join-Path $cand "Warudo_Data\StreamingAssets")) {
            return (Resolve-Path $cand).Path
        }
    }

    throw "Could not auto-detect Warudo installation. Re-run with -WarudoPath '<path-to-Warudo>'."
}

$resolvedWarudo = Find-WarudoPath -ExplicitPath $WarudoPath
$playgroundDir = Join-Path $resolvedWarudo "Warudo_Data\StreamingAssets\Playground"
$targetFile = Join-Path $playgroundDir "KestrelWarudoPlugin.cs"

if ($Uninstall) {
    if (Test-Path $targetFile) {
        Remove-Item -Path $targetFile -Force
        Write-Host "[Kestrel-Warudo] Removed $targetFile"
    } else {
        Write-Host "[Kestrel-Warudo] Plugin is not currently installed at $targetFile"
    }
    exit 0
}

$sourceFile = Join-Path $PSScriptRoot "KestrelWarudoPlugin.cs"
if (-not (Test-Path $sourceFile)) {
    throw "Missing source plugin file: $sourceFile"
}

if (-not (Test-Path $playgroundDir)) {
    New-Item -ItemType Directory -Force -Path $playgroundDir | Out-Null
}

Copy-Item -Path $sourceFile -Destination $targetFile -Force
Write-Host "[Kestrel-Warudo] Installed KestrelWarudoPlugin.cs -> $targetFile"
Write-Host "[Kestrel-Warudo] Launch (or keep open for hot-reload) Warudo, then choose 'Kestrel' in Setup Motion Capture."
