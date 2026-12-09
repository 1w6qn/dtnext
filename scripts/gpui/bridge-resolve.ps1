#requires -Version 7.0
[CmdletBinding()]
param([Parameter(Mandatory)][string]$GameDir, [ValidateSet('runtime','solver')][string]$Purpose='solver')
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $repo 'scripts/lib/desktop/client.ps1')
. (Join-Path $repo 'scripts/lib/desktop/bridge-cli.ps1')
$resolved=Resolve-DesktopBridgeCli -Repo $repo -GameDir $GameDir -Purpose $Purpose
@{path=$resolved.Path} | ConvertTo-Json -Compress
