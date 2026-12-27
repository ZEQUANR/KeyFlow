param([switch]$Test, [switch]$Preview, [switch]$Offline)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $projectCargo = Join-Path $PSScriptRoot 'build\cargo'
    if (Test-Path -LiteralPath "$projectCargo\bin\cargo.exe") {
        $env:CARGO_HOME = $projectCargo
        $env:RUSTUP_HOME = Join-Path $PSScriptRoot 'build\rustup'
        $env:Path = "$projectCargo\bin;$env:Path"
    }
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'build\target'
    # Avoid disclosing the local workspace and Cargo cache paths in panic locations.
    $flags = @()
    if ($previousFlags) { $flags += $previousFlags }
    elseif ($env:RUSTFLAGS) { $flags += $env:RUSTFLAGS -split '\s+' }
    $flags += "--remap-path-prefix=$PSScriptRoot=."
    $flags += '--remap-path-prefix=' + $PSScriptRoot.Replace('\','/') + '=.'
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    New-Item -ItemType Directory -Force -Path build,dist | Out-Null
    $opts = @('--release','--locked')
    if ($Offline) { $opts += '--offline' }
    if ($Test) {
        cargo test @opts
        if ($LASTEXITCODE) { throw 'Tests failed' }
    }
    if ($Preview) {
        cargo build @opts --features png
        if ($LASTEXITCODE) { throw 'Preview build failed' }
        & .\build\target\release\keyflow.exe --preview | Out-Null
        if ($LASTEXITCODE) { throw 'Preview failed' }
        Copy-Item -LiteralPath build\rust.png -Destination preview-rust.png
        Copy-Item -LiteralPath build\target-picker.png -Destination preview-programs.png
    }
    cargo rustc @opts -- -C target-feature=+crt-static
    if ($LASTEXITCODE) { throw 'Release build failed' }
    Copy-Item -LiteralPath build\target\release\keyflow.exe -Destination dist\KeyFlow-Rust.exe
    Get-Item dist\KeyFlow-Rust.exe | Select-Object FullName,Length
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
