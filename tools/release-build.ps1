# Release build for publishing: the exe must not contain the builder's Windows user name or folders
# (cargo and rustup paths end up in panic messages). Output: target\dist\release\slidediff.exe
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$env:USERPROFILE\.rustup" }
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$cargo=cargo --remap-path-prefix=$rustup=rustup --remap-path-prefix=$root=slidediff"
$env:CARGO_TARGET_DIR = "$root\target\dist"
Push-Location $root
try { cargo build --release; if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' } } finally { Pop-Location }
$exe = "$root\target\dist\release\slidediff.exe"
$name = [Environment]::UserName
$hits = (Select-String -Path $exe -Pattern $name -Encoding ascii -SimpleMatch -List | Measure-Object).Count
if ($hits) { throw "$exe still contains the user name '$name'" }
"${exe}: no user name inside"
