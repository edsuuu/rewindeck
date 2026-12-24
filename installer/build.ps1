# Compila o aplicativo, monta o instalador com a versão do Cargo.toml em target/.
# Uso: .\installer\build.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

$version = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $version) { throw 'Sem versão no Cargo.toml.' }
$makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
if (-not (Test-Path $makensis)) { throw 'Falta o NSIS: winget install NSIS.NSIS' }

cargo build --release --locked -p rewindeck --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'O aplicativo não compilou.' }
& $makensis /V2 /WX "/DVERSION=$version" "$root\installer\rewindeck.nsi"
if ($LASTEXITCODE) { throw 'O instalador não compilou.' }

"$root\target\Rewindeck-setup-$version.exe"
