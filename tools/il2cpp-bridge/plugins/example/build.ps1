# 构建动态插件示例 hello_plugin.dll。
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
$out = Join-Path $here 'hello_plugin.dll'
& $gcc -shared -O2 -Wall -Wextra -o $out (Join-Path $here 'hello_plugin.c') -static-libgcc
if ($LASTEXITCODE -ne 0) { throw "gcc 编译失败：exit=$LASTEXITCODE" }
Write-Host "已构建：$out"
