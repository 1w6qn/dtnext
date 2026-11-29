#requires -Version 7.0
[CmdletBinding(DefaultParameterSetName = 'Debug')]
param(
    [Parameter(ParameterSetName = 'Release')][switch]$Release,
    [Parameter(ParameterSetName = 'Production')][switch]$Production,
    [switch]$Offline
)
. (Join-Path $PSScriptRoot 'env.ps1')
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $cargoArgs = @('build')
    if ($Offline) { $cargoArgs += '--offline' }
    if (-not $Production) {
        $cargoArgs += '--workspace'
        if ($Release) { $cargoArgs += '--release' }
        & cargo @cargoArgs
        exit $LASTEXITCODE
    }

    # 不编译桥、客户端、基准和内部工具。锁住依赖；从 Cargo 消息拿实际产物路径。
    $cargoArgs += @('--locked', '--profile', 'production', '-p', 'dtnext-bin',
        '-p', 'data-package', '--message-format=json-render-diagnostics')
    $artifacts = @{}
    & cargo @cargoArgs | ForEach-Object {
        $message = $_ | ConvertFrom-Json
        if ($message.reason -eq 'compiler-artifact' -and $message.executable -and
            $message.target.name -in @('dtnext', 'data-package') -and $message.target.kind -contains 'bin') {
            $artifacts[$message.target.name] = $message.executable
        }
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    foreach ($name in @('dtnext', 'data-package')) {
        if (-not $artifacts[$name]) { throw "Cargo 没有返回 $name 的可执行产物" }
        $binary = Get-Item -LiteralPath $artifacts[$name]
        $digest = (Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Output "$name  $($binary.Length) B  $digest  $($binary.FullName)"
    }
} finally {
    Pop-Location
}
