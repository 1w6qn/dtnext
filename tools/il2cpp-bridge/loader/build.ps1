# 构建 il2cpp-bridge 的 d3dcompiler_47 代理加载器。
# 产物：tools\il2cpp-bridge\loader\dist\d3dcompiler_47.dll
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

$candidates = @(
    $env:CC,
    (Join-Path $env:ProgramFiles 'msys64\mingw64\bin\gcc.exe'),
    'D:\Program Files\msys64\mingw64\bin\gcc.exe',
    'C:\msys64\mingw64\bin\gcc.exe'
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }
if (-not $candidates) { throw '找不到 gcc（设置 $env:CC 或安装 msys64 mingw64）' }
$gcc = @($candidates)[0]

$dist = Join-Path $here 'dist'
if (-not (Test-Path -LiteralPath $dist)) { New-Item -ItemType Directory -Force -Path $dist | Out-Null }
$out = Join-Path $dist 'd3dcompiler_47.dll'

& $gcc -shared -O2 -Wall -Wextra -o $out (Join-Path $here 'proxy.c') `
    (Join-Path $here 'd3dcompiler_47.def') -static-libgcc
if ($LASTEXITCODE -ne 0) { throw "gcc 编译失败：exit=$LASTEXITCODE" }

$sha = (Get-FileHash -LiteralPath $out -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Host "已构建：$out"
Write-Host "  sha256=$sha"
