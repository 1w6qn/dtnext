# GPUI 0.2.2 默认只探测一个固定的 Windows SDK 版本。
function Initialize-GpuiShaderCompiler {
    if ($env:GPUI_FXC_PATH -and [IO.File]::Exists($env:GPUI_FXC_PATH)) { return }
    $compiler = Get-Command -Name fxc.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    if (-not $compiler) {
        $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
        $compiler = Get-ChildItem -LiteralPath $kits -Directory -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
            Sort-Object { [version]$_.Name } -Descending |
            ForEach-Object { Join-Path $_.FullName 'x64/fxc.exe' } |
            Where-Object { [IO.File]::Exists($_) } | Select-Object -First 1
    }
    if ($compiler) { $env:GPUI_FXC_PATH = $compiler }
}
