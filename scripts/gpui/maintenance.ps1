#requires -Version 7.0
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('tools','client-bridge')][string]$Kind)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
if (-not $IsWindows -or $repo -notmatch '^[D-Zd-z]:[\\/]') {
    throw '仅允许在 Windows 的非 C 盘仓库构建。'
}
. (Join-Path $scriptsRoot 'env.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/tool-build.ps1')
$env:TMPDIR = $env:TEMP
# This child builds the server workspace, not the GUI's MSVC workspace.
$env:CARGO_TARGET_DIR = Join-Path $repo 'target'
Remove-Item Env:RUSTC,Env:RUSTC_WRAPPER,Env:RUSTC_WORKSPACE_WRAPPER,Env:CARGO_BUILD_TARGET -ErrorAction SilentlyContinue
Push-Location -LiteralPath $repo
try {
    $options = if($Kind -eq 'tools'){
        @('build','--offline','--locked','-p','dtnext-bin','-p','dtnext-base-plan','-p','dtnext-planner','-p','data-package',
          '--bin','dtnext','--bin','dtnext-base-plan','--bin','dtnext-planner','--bin','data-package')
    }else{
        @('build','--offline','--locked','-p','il2cpp-bridge','--lib','--bin','il2cpp-bridge')
    }
    exit (Invoke-VersionedCargo -Repo $repo -CargoArguments $options)
} finally { Pop-Location }
