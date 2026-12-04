#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('Build', 'Run', 'Publish', 'Package', 'Clean')]
    [string]$Action = 'Build',
    [ValidateSet('Debug', 'Release')]
    [string]$Configuration = 'Release',
    [ValidateSet('win-x64', 'win-arm64')]
    [string]$Runtime = 'win-x64',
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
if ($Action -eq 'Clean') {
    & (Join-Path $PSScriptRoot 'clean.ps1')
    return
}
. (Join-Path $PSScriptRoot 'use-toolchain.ps1')

$target = if ($Runtime -eq 'win-x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
$profile = $Configuration.ToLowerInvariant()
$targetRoot = if ($env:CARGO_TARGET_DIR) {
    [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $projectRoot)
} else {
    Join-Path $projectRoot 'src-tauri/target'
}
if ($OutputDirectory) {
    $OutputDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
}

Push-Location $projectRoot
try {
    if (-not (Test-Path -LiteralPath 'node_modules/@tauri-apps/cli/package.json' -PathType Leaf)) {
        Invoke-LauncherCommand npm.cmd @('ci', '--no-audit', '--no-fund')
    }

    if ($Action -eq 'Run') {
        Invoke-LauncherCommand npm.cmd @('run', 'tauri', '--', 'dev', '--target', $target)
        return
    }

    $argsForBuild = @('run', 'tauri', '--', 'build', '--target', $target, '--ci', '--no-binary-patching')
    if ($Configuration -eq 'Debug') { $argsForBuild += '--debug' }
    if ($Action -eq 'Package') { $argsForBuild += @('--bundles', 'nsis') }
    else { $argsForBuild += '--no-bundle' }
    Invoke-LauncherCommand npm.cmd ($argsForBuild + @('--', '--locked'))

    if ($Action -eq 'Build') { return }

    $version = (Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json).version
    if (-not $OutputDirectory) { $OutputDirectory = Join-Path $projectRoot 'artifacts/release' }
    $null = [IO.Directory]::CreateDirectory($OutputDirectory)
    $targetOutput = Join-Path $targetRoot "$target/$profile"
    $files = [ordered]@{}
    $files["CodexProxyLauncher-$version-$Runtime.exe"] = Join-Path $targetOutput 'codex-proxy-launcher.exe'
    if ($Action -eq 'Package') {
        $installer = @(Get-ChildItem -LiteralPath (Join-Path $targetOutput 'bundle/nsis') -Filter "*_$($version)_*-setup.exe" -File)
        if ($installer.Count -ne 1) { throw "Expected one NSIS installer for $version in the $target output." }
        $files["CodexProxyLauncher-$version-$Runtime-setup.exe"] = $installer[0].FullName
    }

    foreach ($file in $files.GetEnumerator()) {
        $destination = Join-Path $OutputDirectory $file.Key
        Copy-Item -LiteralPath $file.Value -Destination $destination
        $sha256 = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
        Set-Content -LiteralPath "$destination.sha256" -Value "$sha256  $($file.Key)" -Encoding ascii
        "Published $destination" | Out-Host
    }
} finally {
    Pop-Location
}
