function Get-InstalledResourceVersion([string]$GameDir) {
    # Same precedence as data-package's Installed::open. An unreadable update
    # manifest is not evidence that the factory resources are active.
    foreach ($relative in @(
        'Arknights_Data/PersistentData/Bundles/hot_update_list.json',
        'Arknights_Data/StreamingAssets/AB/Windows/hot_update_list.json'
    )) {
        $entry = $null
        $candidate = $GameDir
        foreach ($segment in $relative.Split('/')) {
            $candidate = Join-Path $candidate $segment
            try { $entry = Get-Item -LiteralPath $candidate -Force -ErrorAction Stop }
            catch [System.Management.Automation.ItemNotFoundException] { $entry = $null; break }
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { return }
        }
        if ($null -eq $entry) { continue }
        if ($entry.PSIsContainer -or $entry.Length -gt 64MB) { return }
        $stream = [IO.File]::OpenRead($entry.FullName)
        try {
            if ($stream.Length -gt 64MB) { return }
            $doc = [System.Text.Json.JsonDocument]::Parse($stream)
            try {
                $id = $doc.RootElement.GetProperty('versionId').GetString()
                if ($id -cmatch '\A[A-Za-z0-9_-]{1,96}\z') { return $id }
            } finally { $doc.Dispose() }
        } finally { $stream.Dispose() }
        return
    }
}
