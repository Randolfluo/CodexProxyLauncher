#requires -Version 7.0
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable, [switch]$KeepOpen)

$ErrorActionPreference = 'Stop'
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$mutexName = 'Local\CodexProxyLauncher.Tray'
$existing = $null
try {
    $existing = [Threading.Mutex]::OpenExisting($mutexName)
    throw 'Exit the other Codex Proxy Launcher before starting this desktop smoke test.'
} catch [Threading.WaitHandleCannotBeOpenedException] {
    # The test owns the next normal instance and can safely exercise reuse.
} finally { if ($existing) { $existing.Dispose() } }

if (-not ('LauncherDesktopDpi' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class LauncherDesktopDpi {
    [DllImport("user32.dll")] private static extern IntPtr GetWindowDpiAwarenessContext(IntPtr window);
    [DllImport("user32.dll")] private static extern bool AreDpiAwarenessContextsEqual(IntPtr first, IntPtr second);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    public static bool IsPerMonitorV2(IntPtr window) {
        return AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(window), new IntPtr(-4));
    }
}
'@
}

$primary = Start-Process -FilePath $Executable -ArgumentList '--tray' -WindowStyle Hidden -PassThru
$passed = $false
try {
    if ($primary.WaitForExit(1200)) { throw "The tray process exited with code $($primary.ExitCode)." }
    $primary.Refresh()
    if ($primary.MainWindowTitle -ne '') { throw 'Settings appeared during tray-only startup.' }
    $trayMiB = [math]::Round($primary.WorkingSet64 / 1MB, 1)
    $duplicate = Start-Process -FilePath $Executable -WindowStyle Hidden -PassThru
    try {
        if (-not $duplicate.WaitForExit(8000) -or $duplicate.ExitCode -ne 0) {
            throw 'The duplicate process did not hand activation to the original.'
        }
    } finally { $duplicate.Dispose() }

    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 120
        $primary.Refresh()
        if ($primary.HasExited) { throw 'The original launcher exited during activation.' }
    } while ($primary.MainWindowTitle -ne 'Codex Proxy Launcher' -and [DateTime]::UtcNow -lt $deadline)

    if ($primary.MainWindowTitle -ne 'Codex Proxy Launcher' -or
        -not [LauncherDesktopDpi]::IsPerMonitorV2($primary.MainWindowHandle)) {
        throw 'The original process did not create a settings window with per-monitor V2 DPI.'
    }
    $openMiB = [math]::Round($primary.WorkingSet64 / 1MB, 1)
    $dpi = [LauncherDesktopDpi]::GetDpiForWindow($primary.MainWindowHandle)
    $passed = $true
    "PASS: tray-only startup, duplicate activation in PID $($primary.Id), and per-monitor V2 ($dpi DPI)."
    "Working set of launcher process: $trayMiB MiB in tray, $openMiB MiB with settings open."
} finally {
    if ((-not $KeepOpen -or -not $passed) -and -not $primary.HasExited) { Stop-Process -InputObject $primary }
    $primary.Dispose()
}
