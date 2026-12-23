# Builds installer/out/slidediff-setup-<version>.exe from the release exe (Inno Setup 6.3+).
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$version = [regex]::Match((Get-Content -Raw "$root\Cargo.toml"), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (-not $version) { throw 'version not found in Cargo.toml' }
$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = (Get-ChildItem "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" -ErrorAction SilentlyContinue | Select-Object -First 1).FullName }
if (-not $iscc) { throw 'Inno Setup 6 (iscc) not found' }
& "$PSScriptRoot\notices.ps1"
& $iscc "/DAppVersion=$version" "$PSScriptRoot\slidediff.iss"
if ($LASTEXITCODE -ne 0) { throw 'iscc failed' }
