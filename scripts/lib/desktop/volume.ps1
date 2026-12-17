# Disk letters are a user choice, not a trust boundary. Reject UNC, mapped
# shares, device and drive-relative paths before any filesystem operation.
function Test-DesktopLocalVolume([string]$Path) {
    if (-not $IsWindows -or $Path -notmatch '^[A-Z]:[\\/]' -or
        $Path.Substring(2).Contains(':') -or -not [IO.Path]::IsPathFullyQualified($Path)) { return $false }
    try {
        $drive = [IO.DriveInfo]::new($Path.Substring(0, 2))
        return $drive.DriveType -in @('Fixed','Removable','Ram') -and $drive.IsReady
    } catch { return $false }
}
