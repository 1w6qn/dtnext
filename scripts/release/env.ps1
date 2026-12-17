# Load project-local Rust toolchain and build environment.
$ErrorActionPreference = 'Stop'
$proj = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$rust = Join-Path $proj 'tmp\rust'

$env:RUSTUP_TOOLCHAIN = $null
$env:CARGO_HOME = Join-Path $rust 'cargo'
$env:RUSTUP_HOME = Join-Path $rust 'rustup'
$env:TMP = Join-Path $proj 'tmp\temp'
$env:TEMP = $env:TMP
New-Item -ItemType Directory -Force $env:TMP | Out-Null

$gccBin = 'D:\Program Files\msys64\mingw64\bin'
$env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $gccBin + ';' + $env:PATH
