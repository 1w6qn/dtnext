#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$plan = $args[0] -eq '-Plan'
$tokens = @($args | Select-Object -Skip ([int]$plan))
$tool = if ($tokens.Count) { $tokens[0] } else { 'server' }
$parameters = @($tokens | Select-Object -Skip 1)
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location -LiteralPath $repo
. "$PSScriptRoot/tool-catalog.ps1"
$spec = (Get-DtnextToolCatalog)[$tool]
if (!$spec -or $spec.Gui -or $spec.WindowsPath -notlike '*.exe') {
    throw "无法运行「$tool」。运行 ./dev.ps1 help 查看可执行工具。"
}

$exe = [IO.Path]::GetFileName($spec.WindowsPath)
$options = @('build', '-p', $spec.Package, '--bin', [IO.Path]::GetFileNameWithoutExtension($exe))
if ($spec.Features) { $options += @('--features', ($spec.Features -join ',')) }
if ($spec.WindowsPath -like 'target/release/*') { $options += '--release' }
if ($tool -eq 'server' -and !($parameters -cmatch '^--config(=|$)')) {
    $parameters = @('--config', 'config/dtnext.toml') + $parameters
}
if ($plan) {
    "cargo $options"
    $display = foreach ($value in $parameters) {
        if ($value -match '\s') { "'$($value.Replace("'","''"))'" } else { $value }
    }
    "$exe $display"
    exit 0
}

. "$repo/scripts/env.ps1"
. "$PSScriptRoot/desktop/tool-build.ps1"
$artifacts = @{}
$code = Invoke-VersionedCargo -Repo $repo -CargoArguments $options -BuiltArtifacts ([ref]$artifacts)
if ($code -ne 0) { exit $code }
if (!$artifacts[$exe]) { throw "Cargo 没有返回 $exe 的可执行产物。" }
& $artifacts[$exe] @parameters
exit $LASTEXITCODE
