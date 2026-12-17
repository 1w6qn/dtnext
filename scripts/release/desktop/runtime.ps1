# Microsoft self-contained portable release. No local profile, module or
# credential is copied from the build machine. Update the version and hash
# together using https://github.com/PowerShell/PowerShell/releases/tag/v7.7.1
function Add-DesktopRuntime([string]$Stage, [string]$Repository, [string]$RuntimeZip, [switch]$Offline) {
    $version = '7.7.1'
    $sha = '8f4c3878c8da9a5a599c23294fd585ab3c4269a4ec140cf18b7904cdca132a48'
    $name = "PowerShell-$version-win-x64.zip"
    $url = "https://github.com/PowerShell/PowerShell/releases/download/v$version/$name"
    if (-not $RuntimeZip) {
        $cache = Join-Path $Repository 'target/release-runtime'
        $RuntimeZip = Join-Path $cache $name
        if (-not [IO.File]::Exists($RuntimeZip) -and -not $Offline) {
            [void][IO.Directory]::CreateDirectory($cache)
            $temp = Join-Path $cache ([guid]::NewGuid().ToString('N') + '.partial')
            try {
                Invoke-WebRequest -Uri $url -OutFile $temp -TimeoutSec 240
                if ((Get-FileHash -LiteralPath $temp).Hash -ine $sha) { throw "Checksum mismatch: $name" }
                [IO.File]::Move($temp, $RuntimeZip)
            } finally {
                if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
            }
        }
    }
    if (-not [IO.File]::Exists($RuntimeZip)) { throw "离线构建需要 $name：请放入 $RuntimeZip 或传入 -RuntimeZip。" }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $RuntimeZip).Hash -ine $sha) { throw "Checksum mismatch: $name" }
    $homePath = Join-Path $Stage 'runtime/pwsh'
    [IO.Compression.ZipFile]::ExtractToDirectory($RuntimeZip, $homePath)
    foreach ($file in @('pwsh.exe','pwsh.dll','hostfxr.dll','LICENSE.txt','ThirdPartyNotices.txt')) {
        if (-not [IO.File]::Exists((Join-Path $homePath $file))) { throw "Portable runtime incomplete: $file" }
    }
    return [ordered]@{ version=$version; source=$url; sha256=$sha }
}
