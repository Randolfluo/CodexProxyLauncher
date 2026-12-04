$launcherProjectRoot = Split-Path -Parent $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $roots = @($launcherProjectRoot)
    if (Get-Command git -ErrorAction SilentlyContinue) {
        $common = & git -C $launcherProjectRoot rev-parse --path-format=absolute --git-common-dir 2>$null
        if ($LASTEXITCODE -eq 0 -and $common) { $roots += Split-Path -Parent $common }
    }
    foreach ($root in $roots) {
        $cache = Join-Path $root '.tools/rust-migration'
        $bin = Join-Path $cache 'cargo/bin'
        if (Test-Path -LiteralPath (Join-Path $bin 'cargo.exe') -PathType Leaf) {
            $env:CARGO_HOME = Join-Path $cache 'cargo'
            $env:RUSTUP_HOME = Join-Path $cache 'rustup'
            $env:Path = $bin + [IO.Path]::PathSeparator + $env:Path
            break
        }
    }
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Rust and Cargo are required. See scripts/README.md.'
}
if (-not (Get-Command npm.cmd -ErrorAction SilentlyContinue)) {
    throw 'Node.js and npm are required. See scripts/README.md.'
}

function Invoke-LauncherCommand {
    param([string]$Name, [string[]]$Arguments)
    & $Name @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$Name $($Arguments -join ' ') failed with exit code $LASTEXITCODE." }
}
