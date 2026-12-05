#requires -Version 7.0
[CmdletBinding()]
param([string]$Tag, [switch]$WithInstaller)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'use-toolchain.ps1')
$assets = Join-Path $projectRoot ("artifacts/ci/" + [Guid]::NewGuid().ToString('N') + "/release-assets")
$project = Join-Path $projectRoot 'src-tauri/Cargo.toml'
$build = Join-Path $PSScriptRoot 'build.ps1'

Push-Location $projectRoot
try {
    $version = (Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json).version
    if ($Tag -and $Tag -cne "v$version") { throw "Release tag '$Tag' does not match version '$version'." }
    if (-not (Test-Path -LiteralPath 'node_modules/@tauri-apps/cli/package.json' -PathType Leaf)) {
        Invoke-LauncherCommand npm.cmd @('ci', '--no-audit', '--no-fund')
    }
    Invoke-LauncherCommand npm.cmd @('test')
    Invoke-LauncherCommand npm.cmd @('run', 'build')
    Invoke-LauncherCommand cargo @('fmt', '--check', '--manifest-path', $project)
    Invoke-LauncherCommand cargo @('clippy', '--locked', '--all-targets', '--features', 'tauri/custom-protocol', '--manifest-path', $project, '--', '-D', 'warnings')
    Invoke-LauncherCommand cargo @('test', '--locked', '--features', 'tauri/custom-protocol', '--manifest-path', $project)
    & ./tests/docs-links.ps1 | Out-Host

    $action = if ($WithInstaller) { 'Package' } else { 'Publish' }
    & $build -Action $action -OutputDirectory $assets
    if ($WithInstaller) { & ./tests/installer-hook.ps1 | Out-Host }
    & ./tests/release-assets.ps1 -Directory $assets -Version $version -Tag $Tag -WithInstaller:$WithInstaller | Out-Host
    $portable = Join-Path $assets "CodexProxyLauncher-$version-win-x64.exe"
    & ./tests/compatibility.ps1 -Executable $portable | Out-Host
} finally {
    Pop-Location
}

$assets
