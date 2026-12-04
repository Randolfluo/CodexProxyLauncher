#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][string]$Version,
    [string]$Tag,
    [switch]$WithInstaller
)

$ErrorActionPreference = 'Stop'
$Directory = (Resolve-Path -LiteralPath $Directory).Path
$root = Split-Path -Parent $PSScriptRoot
if ($Tag -and $Tag -cne "v$Version") { throw "Release tag '$Tag' does not match version '$Version'." }

$portableName = "CodexProxyLauncher-$Version-win-x64.exe"
$names = @($portableName)
if ($WithInstaller) { $names += "CodexProxyLauncher-$Version-win-x64-setup.exe" }
$expected = $names + @($names | ForEach-Object { "$_.sha256" })
$actual = @(Get-ChildItem -LiteralPath $Directory -File | Select-Object -ExpandProperty Name)
if (Compare-Object -ReferenceObject ($expected | Sort-Object) -DifferenceObject ($actual | Sort-Object) -CaseSensitive) {
    throw 'Release directory does not contain the expected executables and checksums.'
}
foreach ($name in $names) {
    $executable = Join-Path $Directory $name
    $hash = (Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksum = (Get-Content -LiteralPath "$executable.sha256" -Raw).Trim()
    if ($checksum -cne "$hash  $name") { throw "SHA-256 mismatch for $name." }
    $versionInfo = (Get-Item -LiteralPath $executable).VersionInfo
    if ("$($versionInfo.ProductMajorPart).$($versionInfo.ProductMinorPart).$($versionInfo.ProductBuildPart)" -ne ($Version -split '-')[0]) {
        throw "The file version of $name does not match $Version."
    }
}

if (-not ('LauncherReleaseResources' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class LauncherReleaseResources {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr LoadLibraryEx(string name, IntPtr file, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern int SizeofResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll")]
    private static extern IntPtr LockResource(IntPtr resource);
    [DllImport("kernel32.dll")]
    private static extern bool FreeLibrary(IntPtr module);

    public static byte[] Read(string file, int id, int type) {
        var module = LoadLibraryEx(file, IntPtr.Zero, 2 | 32);
        if (module == IntPtr.Zero) throw new System.ComponentModel.Win32Exception();
        try {
            var resource = FindResource(module, new IntPtr(id), new IntPtr(type));
            if (resource == IntPtr.Zero) throw new System.ComponentModel.Win32Exception();
            var bytes = new byte[SizeofResource(module, resource)];
            var contents = LockResource(LoadResource(module, resource));
            if (contents == IntPtr.Zero || bytes.Length == 0) throw new InvalidOperationException("Empty PE resource.");
            Marshal.Copy(contents, bytes, 0, bytes.Length);
            return bytes;
        } finally { FreeLibrary(module); }
    }
}
'@
}
$portable = Join-Path $Directory $portableName
$reader = [IO.BinaryReader]::new([IO.File]::OpenRead($portable))
try {
    if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'The portable executable has no MZ header.' }
    $reader.BaseStream.Position = 0x3c
    $reader.BaseStream.Position = $reader.ReadUInt32()
    if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
        throw 'The portable executable does not target Windows x64.'
    }
} finally { $reader.Dispose() }

function Read-Resource([int]$Id, [int]$Type) {
    [Text.Encoding]::UTF8.GetString([LauncherReleaseResources]::Read($portable, $Id, $Type)).Trim([char]0xfeff)
}
$manifest = Read-Resource 1 24
if ($manifest -notmatch '<dpiAwareness[^>]*>PerMonitorV2, PerMonitor</dpiAwareness>' -or
    $manifest -notmatch 'requestedExecutionLevel level="asInvoker"') {
    throw 'The embedded manifest must enable per-monitor V2 DPI and standard-user startup.'
}
foreach ($item in @(@{ Id = 210; Name = 'LICENSE' }, @{ Id = 211; Name = 'THIRD_PARTY_NOTICES.md' })) {
    $source = Get-Content -Raw -Encoding utf8 -LiteralPath (Join-Path $root $item.Name)
    if ((Read-Resource $item.Id 10).Replace("`r`n", "`n") -cne $source.Replace("`r`n", "`n")) {
        throw "The embedded $($item.Name) differs from the source."
    }
}
$licenses = Read-Resource 212 10
if ($licenses -notmatch '(?m)^\s+tauri \d' -or $licenses -notmatch '(?m)^\s+@tauri-apps/api \d' -or
    $licenses -notmatch 'License texts supplied by the dependency packages') {
    throw 'The portable executable is missing bundled Rust or JavaScript dependency licenses.'
}
Write-Output 'PASS: release filenames, binary versions, SHA-256, x64 PE header, DPI manifest and embedded notices.'
