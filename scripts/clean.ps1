#requires -Version 7.0
[CmdletBinding(SupportsShouldProcess)]
param()

$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath (Split-Path -Parent $PSScriptRoot)).FullName.TrimEnd('\')
foreach ($relative in 'dist', 'frontend/generated', 'src-tauri/target', 'src-tauri/gen') {
    $path = Join-Path $root $relative
    if (-not (Test-Path -LiteralPath $path)) { continue }
    $item = Get-Item -LiteralPath $path -Force
    if (-not $item.FullName.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase) -or
        -not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected generated directory '$($item.FullName)'."
    }
    $parent = $item.Parent
    while ($parent.FullName -ne $root) {
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Generated directory '$($item.FullName)' is inside a reparse point."
        }
        $parent = $parent.Parent
    }
    if ($PSCmdlet.ShouldProcess($item.FullName, 'Remove generated build output')) {
        Remove-Item -LiteralPath $item.FullName -Recurse -Force
    }
}
