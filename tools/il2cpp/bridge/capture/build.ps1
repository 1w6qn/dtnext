# 编译官方客户端抓包代理 DLL（d3dcompiler_47 代理）。
#
# 用法：pwsh -File tools\il2cpp\bridge\capture\build.ps1
# 产物：tools\il2cpp\bridge\capture\dist\d3dcompiler_47.dll
#
# 只依赖 mingw-w64 的 gcc；不需要 Visual Studio / Windows SDK。

[CmdletBinding()]
param(
    [string]$OutDir,
    [string]$Gcc
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$proxyDir = Join-Path $here 'proxy'
if (-not $OutDir) { $OutDir = Join-Path $here 'dist' }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

if (-not $Gcc) {
    $candidates = @(
        $env:CC,
        (Join-Path $env:ProgramFiles 'msys64\mingw64\bin\gcc.exe'),
        'D:\Program Files\msys64\mingw64\bin\gcc.exe',
        (Get-Command gcc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue)
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }
    $Gcc = $candidates | Select-Object -First 1
}
if (-not $Gcc) {
    throw "找不到 x86_64 mingw-w64 的 gcc.exe；用 -Gcc 指定，或安装 msys2 的 mingw64 工具链。"
}

$src = Join-Path $proxyDir 'proxy.c'
$def = Join-Path $proxyDir 'd3dcompiler_47.def'
$out = Join-Path $OutDir 'd3dcompiler_47.dll'

Write-Host "gcc : $Gcc"
Write-Host "out : $out"

& $Gcc -shared -O2 -Wall -Wextra -o $out $src $def -lwinhttp -lws2_32 -static-libgcc 2>&1 |
    ForEach-Object { Write-Host "  $_" }
if ($LASTEXITCODE -ne 0) { throw "gcc 退出码 $LASTEXITCODE" }

$item = Get-Item -LiteralPath $out
$hash = (Get-FileHash -LiteralPath $out -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Host ("built: {0} bytes  sha256={1}" -f $item.Length, $hash)
