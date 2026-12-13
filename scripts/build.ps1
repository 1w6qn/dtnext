#requires -Version 7.0
[CmdletBinding(DefaultParameterSetName = 'Debug')]
param(
    [Parameter(ParameterSetName = 'Release')][switch]$Release,
    [Parameter(ParameterSetName = 'Production')][switch]$Production,
    [Parameter(ParameterSetName = 'Debug')]
    [Parameter(ParameterSetName = 'Release')][switch]$ServerOnly,
    [switch]$Offline
)
. (Join-Path $PSScriptRoot 'env.ps1')
. (Join-Path $PSScriptRoot 'lib/desktop/tool-build.ps1')
$repo = Split-Path -Parent $PSScriptRoot
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $cargoArgs = @('build')
    if ($Offline) { $cargoArgs += '--offline' }
    if (-not $Production) {
        if ($ServerOnly) {
            $cargoArgs += @('-p', 'dtnext-bin', '--bin', 'dtnext')
        } else {
            $cargoArgs += '--workspace'
        }
        if ($Release) { $cargoArgs += '--release' }
        exit (Invoke-VersionedCargo -Repo $repo -CargoArguments $cargoArgs)
    }

    # 不编译桥、客户端、基准和内部工具。锁住依赖；从 Cargo 消息拿实际产物路径。
    $cargoArgs += @('--locked', '--profile', 'production', '-p', 'dtnext-bin', '-p', 'data-package')
    $artifacts = @{}
    $code = Invoke-VersionedCargo -Repo $repo -CargoArguments $cargoArgs -BuiltArtifacts ([ref]$artifacts)
    if ($code -ne 0) { exit $code }
    foreach ($name in @('dtnext', 'data-package')) {
        $exe = $name + '.exe'
        if (-not $artifacts[$exe]) { throw "Cargo 没有返回 $name 的可执行产物" }
        $binary = Get-Item -LiteralPath $artifacts[$exe]
        $digest = (Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Output "$name  $($binary.Length) B  $digest  $($binary.FullName)"
    }
} finally {
    Pop-Location
}
