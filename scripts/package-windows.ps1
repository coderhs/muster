# Build the Windows installer of Muster, on Windows.
#
#   scripts\package-windows.ps1
#
# The result is target\package\Muster_<version>_<x64|arm64>-setup.exe, built for the
# machine it runs on. It installs for the current user and needs no administrator.
#
# Build needs: the Visual Studio C++ Build Tools, plus the Rust and Node in mise.toml.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = (Resolve-Path "$PSScriptRoot\..").Path
function Invoke-Step([scriptblock]$step) {
    & $step
    if ($LASTEXITCODE) { throw "failed ($LASTEXITCODE): $step" }
}
# Keep this machine's folder names out of the binaries. (Encoded, as they may hold spaces.)
$sep = [char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/build$sep--remap-path-prefix=$root=/build/muster"

Push-Location $root
try {
    Invoke-Step { cargo build --release -p musterd -p muster-hook -p muster-cli }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
    Set-Location app
    if (-not (Test-Path node_modules\.bin)) { Invoke-Step { npm ci } }
    $env:MUSTER_BIN_DIR = "$target\release"
    Invoke-Step { node scripts/prepare-sidecars.mjs }
    $appTarget = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\app\src-tauri\target" }
    # Built here and not by Tauri, which runs it through cmd.exe: a broken AutoRun entry in
    # the registry makes that fail although the build worked.
    Invoke-Step { node node_modules/vite/bin/vite.js build }
    $config = "$root\target\tauri.prebuilt.conf.json"
    Set-Content $config '{ "build": { "beforeBuildCommand": null } }'
    Invoke-Step { node node_modules/@tauri-apps/cli/tauri.js build --config src-tauri/tauri.bundle.conf.json --config $config --bundles nsis }
    $version = (Get-Content src-tauri\tauri.conf.json -Raw | ConvertFrom-Json).version
    $out = New-Item -ItemType Directory -Force "$root\target\package"
    Get-ChildItem "$appTarget\release\bundle\nsis\Muster_${version}_*-setup.exe" | ForEach-Object {
        Copy-Item $_ $out -Force
        Join-Path $out $_.Name
    }
} finally {
    Pop-Location
}
