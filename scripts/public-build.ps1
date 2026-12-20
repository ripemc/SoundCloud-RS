# Run in a child scope. Restore the caller's Cargo flags even on failure.
param([ValidateSet('build','test')][string]$Action='build')
$ErrorActionPreference='Stop'
$previous=$env:CARGO_ENCODED_RUSTFLAGS
Push-Location (Split-Path $PSScriptRoot)
try {
    $flags = @()
    foreach ($pair in @(@($env:USERPROFILE,'/user'),@($env:CARGO_HOME,'/cargo'),@($PWD.Path,'/project'))) {
        if (!$pair[0]) { continue }
        foreach ($path in @($pair[0],$pair[0].Replace('\','/'))) {
            $flags += "--remap-path-prefix=$path=$($pair[1])"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS=$flags -join [char]31
    & .\build.cmd $Action --release --locked
    if ($LASTEXITCODE) { throw "Cargo $Action failed" }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS=$previous
    Pop-Location
}
