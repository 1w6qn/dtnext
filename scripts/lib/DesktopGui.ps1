function Test-DesktopListener([int]$Port, [int]$ProcessId) {
    return [bool](Get-NetTCPConnection -State Listen -LocalPort $Port -LocalAddress 127.0.0.1 -OwningProcess $ProcessId -ErrorAction SilentlyContinue)
}

function Get-DesktopClientVersion([string]$GameDir) {
    $path = Join-Path $GameDir 'Arknights_Data/globalgamemanagers'
    if ((Get-Item -LiteralPath $path).Length -gt 16MB) { throw '无法识别游戏版本。' }
    $raw = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($path))
    $versions = @([regex]::Matches($raw,
        '\x01\x00\x01\x01\x01\x00\x00\x00(?<len>[\x05-\x10])\x00\x00\x00(?<ver>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00') |
        Where-Object { $_.Groups['ver'].Length -eq [int][char]$_.Groups['len'].Value } |
        ForEach-Object { $_.Groups['ver'].Value } | Sort-Object -Unique)
    if ($versions.Count -ne 1) { throw '无法识别唯一的游戏版本，已取消私服启动。' }
    return $versions[0]
}
