#requires -Version 7.0
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Compiler)

$ErrorActionPreference = 'Stop'
$Compiler = (Resolve-Path -LiteralPath $Compiler).Path
$projectRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $projectRoot 'scripts/use-toolchain.ps1')
$fixture = Join-Path $projectRoot ('artifacts/installer-hook/' + [Guid]::NewGuid().ToString('N'))
$destination = Join-Path $fixture 'installed path with spaces'
$null = [IO.Directory]::CreateDirectory($destination)
$source = Join-Path $fixture 'fixture.rs'
$script = Join-Path $fixture 'fixture.nsi'
$setup = Join-Path $fixture 'fixture-setup.exe'
$exe = Join-Path $destination 'codex-proxy-launcher.exe'
$receipt = Join-Path $destination 'arguments.txt'
$hook = Join-Path $projectRoot 'src-tauri/windows/hooks.nsh'

@'
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args != ["--migrate-startup"] {
        return std::process::ExitCode::from(90);
    }
    let directory = std::env::current_exe().unwrap().parent().unwrap().to_owned();
    std::fs::write(directory.join("arguments.txt"), args.join("\n")).unwrap();
    let status = std::fs::read_to_string(directory.join("exit-code.txt")).unwrap();
    std::process::ExitCode::from(status.trim().parse::<u8>().unwrap())
}
'@ | Set-Content -LiteralPath $source -Encoding utf8
Invoke-LauncherCommand rustc @('--edition=2024', $source, '-o', $exe)

$template = @'
Unicode true
Name "Codex Proxy Launcher hook fixture"
OutFile "@SETUP@"
RequestExecutionLevel user
!include "LogicLib.nsh"
!define MAINBINARYNAME "codex-proxy-launcher"
!include "@HOOK@"
Section
  StrCpy $INSTDIR "@DESTINATION@"
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd
'@
$template.Replace('@SETUP@', $setup).Replace('@HOOK@', $hook).Replace('@DESTINATION@', $destination) |
    Set-Content -LiteralPath $script -Encoding utf8BOM
Invoke-LauncherCommand $Compiler @('/V2', $script)

function Test-HookExitCode([int]$Expected) {
    $process = Start-Process -FilePath $setup -ArgumentList '/S' -WindowStyle Hidden -PassThru
    try {
        if (-not $process.WaitForExit(10000)) { throw 'The isolated installer hook timed out.' }
        if ($process.ExitCode -ne $Expected) {
            throw "The isolated installer hook returned $($process.ExitCode), expected $Expected."
        }
    } finally {
        if (-not $process.HasExited) { Stop-Process -InputObject $process }
        $process.Dispose()
    }
}

$exitCode = Join-Path $destination 'exit-code.txt'
Set-Content -LiteralPath $exitCode -Value 0
Test-HookExitCode 0
if ((Get-Content -Raw -LiteralPath $receipt) -ne '--migrate-startup') {
    throw 'The hook used an unexpected executable or argument.'
}
Set-Content -LiteralPath $exitCode -Value 1
Test-HookExitCode 1
Move-Item -LiteralPath $exe -Destination (Join-Path $destination 'missing-executable-fixture.exe')
Test-HookExitCode 2
'PASS: NSIS hook quotes the installed executable, waits for migration, and reports both failure paths.'
