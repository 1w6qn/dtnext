[CmdletBinding()]
param(
    [string]$Cache = "$env:LOCALAPPDATA\PlatformProcess\Cache",
    [string]$Destination = (Join-Path $PSScriptRoot '..\..\data\resource-cache\rhodes-channel'),
    [switch]$FetchPublicImages
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function CheckedPath([string]$Path) {
    $absolute = [IO.Path]::GetFullPath($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path))
    for ($p = $absolute; $p; $p = [IO.Path]::GetDirectoryName($p)) {
        if (Test-Path -LiteralPath $p) {
            if ((Get-Item -LiteralPath $p -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Reparse point rejected: $p"
            }
        }
    }
    return $absolute
}

function ReadRange([string]$File, [long]$Offset, [int]$Length) {
    $path = CheckedPath (Join-Path $Cache $File)
    $stream = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
    try {
        if ($Offset -lt 0 -or $Length -lt 0 -or $Offset + $Length -gt $stream.Length) {
            throw 'Truncated cache range'
        }
        $bytes = [byte[]]::new($Length)
        $stream.Position = $Offset
        $stream.ReadExactly($bytes)
        return ,$bytes
    } finally { $stream.Dispose() }
}

function ReadBody($Entry) {
    $length = $Entry.Length
    $addr = [uint32]$Entry.Address
    if ($length -le 0 -or $length -gt 20MB -or ($addr -shr 31) -ne 1) { throw 'Invalid cache body' }
    $type = ($addr -shr 28) -band 7
    if ($type -eq 0) {
        return ,(ReadRange ('f_{0:x6}' -f ($addr -band 0x0fffffff)) 0 $length)
    }
    $blockSize = @{ 2 = 256; 3 = 1024; 4 = 4096 }[[int]$type]
    if (!$blockSize -or $length -gt $blockSize * (1 + (($addr -shr 24) -band 3))) { throw 'Invalid cache block span' }
    $bank = ($addr -shr 16) -band 255
    return ,(ReadRange "data_$bank" (8192L + $blockSize * ($addr -band 65535)) $length)
}

function ReadJson($Entry) {
    $bytes = ReadBody $Entry
    try {
        return (ConvertFrom-Json -InputObject ([Text.Encoding]::UTF8.GetString($bytes)) -AsHashtable -Depth 50)
    } catch {
        $input = [IO.MemoryStream]::new($bytes)
        $brotli = [IO.Compression.BrotliStream]::new($input, [IO.Compression.CompressionMode]::Decompress)
        $output = [IO.MemoryStream]::new()
        try {
            $buffer = [byte[]]::new(8192)
            while (($n = $brotli.Read($buffer, 0, $buffer.Length)) -gt 0) {
                if ($output.Length + $n -gt 20MB) { throw 'Oversize JSON' }
                $output.Write($buffer, 0, $n)
            }
            return (ConvertFrom-Json -InputObject ([Text.Encoding]::UTF8.GetString($output.ToArray())) -AsHashtable -Depth 50)
        } finally { $brotli.Dispose(); $input.Dispose(); $output.Dispose() }
    }
}

function Field($Object, [string]$Key) {
    if ($Object -is [System.Collections.IDictionary] -and $Object.Contains($Key)) { return $Object[$Key] }
    return $null
}

function SafeId($Value) {
    $id = [string]$Value
    if ($id -cnotmatch '^[A-Za-z0-9_-]{1,128}$') { throw 'Invalid channel ID' }
    return $id
}

function IsSharedPost($Post) {
    foreach ($key in @('isPrivate','isPersonal','onlySelf')) {
        if ((Field $Post $key) -eq $true) { return $false }
    }
    $visibility = Field $Post 'visibility'
    if ($null -ne $visibility -and [string]$visibility -cnotin @('public','PUBLIC','all','ALL')) { return $false }
    foreach ($key in @('title','content')) {
        if ([string](Field $Post $key) -match '仅(?:自身|自己|本人)可见|仅对(?:自身|自己|本人)可见') { return $false }
    }
    return $true
}

function SafeText($Value) {
    if ($Value -isnot [string]) { return '' }
    # Do not export URLs with queries, possible credentials, or signed values.
    return [regex]::Replace($Value, 'https?://[^\s<>"\[\]]*\?[^\s<>"\[\]]*', '[外部链接已省略]', 'IgnoreCase')
}

$apiPrefix = 'https://ak-webview.hypergryph.com/sub-server/communication-channel/api/'
$imageRegex = '^https://web\.hycdn\.cn/arknights/webview/communication_channel/(?:imports/(?:character-avatar|post-image|emoji|text-cover|text-cover-render)/|avatars/v1/)(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+\.(?:png|jpe?g|webp)$'
function ImageKey([string]$Url) {
    if ($Url -cnotmatch $imageRegex) { return $null }
    return ($Url -creplace '-(?:w|h)[0-9]+(?=\.[^.]+$)', '')
}

$Cache = CheckedPath $Cache
$Destination = CheckedPath $Destination
if (!(Test-Path -LiteralPath (Join-Path $Cache 'data_1') -PathType Leaf)) { throw 'No compatible shared WebView cache' }
$index = [IO.File]::Open((CheckedPath (Join-Path $Cache 'data_1')), 'Open', 'Read', 'ReadWrite')
$allowedPrefixes = [Collections.Generic.List[byte[]]]::new()
$allowedPrefixes.Add([Text.Encoding]::ASCII.GetBytes($apiPrefix))
$allowedPrefixes.Add([Text.Encoding]::ASCII.GetBytes('https://web.hycdn.cn/arknights/webview/communication_channel/'))
function HasChannelPrefix([IO.Stream]$Stream,[int]$Length) {
    $start = $Stream.Position
    foreach ($prefix in $allowedPrefixes) {
        if ($Length -lt $prefix.Length) { continue }
        $Stream.Position = $start
        $ok = $true
        foreach ($b in $prefix) {
            if ($Stream.ReadByte() -ne $b) { $ok = $false; break }
        }
        if ($ok) { $Stream.Position = $start; return $true }
    }
    return $false
}
$pages = @{}
$categoriesEntry = $null
$emojisEntry = $null
$images = @{}
try {
    $head = [byte[]]::new(96)
    for ($offset = 8192L; $offset + 256 -le $index.Length; $offset += 256) {
        $index.Position = $offset
        $index.ReadExactly($head)
        $n = [BitConverter]::ToInt32($head, 32)
        if ($n -le 0 -or $n -gt 160) { continue }
        if (!(HasChannelPrefix $index $n)) { continue }
        $keyBytes = [byte[]]::new($n)
        $index.ReadExactly($keyBytes)
        $key = [Text.Encoding]::UTF8.GetString($keyBytes)
        $len = [BitConverter]::ToInt32($head, 44)
        $addr = [BitConverter]::ToUInt32($head, 60)
        if ($len -le 0 -or $addr -eq 0) { continue }
        $entry = @{ Length = $len; Address = $addr }
        if ($key.StartsWith($apiPrefix, [StringComparison]::Ordinal)) {
            $suffix = $key.Substring($apiPrefix.Length)
            if ($suffix -ceq 'categories') { if ($categoriesEntry) { throw 'Ambiguous categories cache' }; $categoriesEntry = $entry }
            elseif ($suffix -ceq 'emojis') { if ($emojisEntry) { throw 'Ambiguous emojis cache' }; $emojisEntry = $entry }
            elseif ($suffix -cmatch '^posts\?category=all&limit=([0-9]+)(?:&cursor=([A-Za-z0-9_%.-]+))?$') {
                $cursor = [uri]::UnescapeDataString($Matches[2] ?? '')
                if ($pages.ContainsKey($cursor)) { throw 'Ambiguous all-post page cache' }
                $pages[$cursor] = $entry
            }
        } else {
            $stem = ImageKey $key
            if ($stem) {
                if (!$images.ContainsKey($stem)) { $images[$stem] = [Collections.Generic.List[object]]::new() }
                $images[$stem].Add($entry)
            }
        }
    }
} finally { $index.Dispose() }

if (!$pages.ContainsKey('')) { throw 'Missing first all-post page; existing manifest preserved' }
$rawPosts = [Collections.Generic.List[object]]::new()
$seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$cursor = ''
$skippedPrivate = 0
do {
    if (!$seen.Add($cursor) -or !$pages.ContainsKey($cursor)) { throw 'Incomplete or looping all-post pagination; existing manifest preserved' }
    $json = ReadJson $pages[$cursor]
    $data = Field $json 'data'
    if ((Field $json 'code') -ne 0 -or $data -isnot [Collections.IDictionary] -or !$data.Contains('posts') -or (Field $data 'hasMore') -isnot [bool]) {
        throw 'Invalid all-post response'
    }
    foreach ($post in @((Field $data 'posts'))) {
        if ($post -isnot [Collections.IDictionary]) { throw 'Invalid post' }
        if (!(IsSharedPost $post)) { $skippedPrivate++; continue }
        $rawPosts.Add($post)
    }
    $more = Field $data 'hasMore'
    $cursor = [string](Field $data 'nextCursor')
    if ($more -and !$cursor) { throw 'Missing next cursor; existing manifest preserved' }
} while ($more)
if ($rawPosts.Count -eq 0) { throw 'Empty all-post cache; existing manifest preserved' }

$mediaDir = CheckedPath (Join-Path $Destination 'media')
$manifestPath = CheckedPath (Join-Path $Destination 'manifest.json')
$old = $null
if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
    $old = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($manifestPath)) -AsHashtable
    $old['posts'] = @((Field $old 'posts') | Where-Object { IsSharedPost $_ })
    if (@(Field $old 'posts').Count -gt $rawPosts.Count) { throw 'Refusing to replace a larger existing manifest' }
}
[IO.Directory]::CreateDirectory($mediaDir) | Out-Null
$resolved = @{}
$missing = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$downloaded = 0L
$fetched = 0
$fetchFailures = 0
$attempted = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
function ImageExtension([byte[]]$Bytes) {
    if ($Bytes.Length -ge 8 -and [Convert]::ToHexString($Bytes,0,8) -ceq '89504E470D0A1A0A') { return 'png' }
    if ($Bytes.Length -ge 4 -and $Bytes[0] -eq 255 -and $Bytes[1] -eq 216 -and $Bytes[-2] -eq 255 -and $Bytes[-1] -eq 217) { return 'jpg' }
    if ($Bytes.Length -ge 12 -and [Text.Encoding]::ASCII.GetString($Bytes,0,4) -ceq 'RIFF' -and [Text.Encoding]::ASCII.GetString($Bytes,8,4) -ceq 'WEBP') { return 'webp' }
    return $null
}
function StoreImage([byte[]]$Bytes, [string]$Extension) {
    $name = ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes))).ToLowerInvariant() + ".$Extension"
    $path = CheckedPath (Join-Path $mediaDir $name)
    if (!(Test-Path -LiteralPath $path)) {
        $temp = CheckedPath (Join-Path $mediaDir ('.' + [guid]::NewGuid().ToString('N') + '.tmp'))
        try { [IO.File]::WriteAllBytes($temp, $Bytes); [IO.File]::Move($temp, $path, $false) }
        finally { if (Test-Path -LiteralPath $temp) { [IO.File]::Delete($temp) } }
    } elseif (![Linq.Enumerable]::SequenceEqual([byte[]][IO.File]::ReadAllBytes($path), $Bytes)) {
        throw 'Existing image does not match its content hash'
    }
    return "media/$name"
}
function FetchImage([string]$Url) {
    if (!$FetchPublicImages -or !(ImageKey $Url) -or !$attempted.Add($Url) -or $script:downloaded -ge 128MB) { return $null }
    $uri = [uri]$Url
    if ($uri.Scheme -cne 'https' -or $uri.IdnHost -cne 'web.hycdn.cn' -or $uri.Port -ne 443 -or $uri.UserInfo -or $uri.Query -or $uri.Fragment) { return $null }
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $handler.UseProxy = $false
    $handler.UseDefaultCredentials = $false
    $handler.PreAuthenticate = $false
    $handler.Credentials = $null
    $client = [Net.Http.HttpClient]::new($handler)
    $cancel = [Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds(8))
    $response = $null
    $stream = $null
    $output = $null
    try {
        $response = $client.GetAsync($uri, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $cancel.Token).GetAwaiter().GetResult()
        $length = $response.Content.Headers.ContentLength
        $mime = if ($response.Content.Headers.ContentType) { $response.Content.Headers.ContentType.MediaType } else { '' }
        if ($response.StatusCode -ne [Net.HttpStatusCode]::OK -or $mime -cnotin @('image/png','image/jpeg','image/webp') -or ($null -ne $length -and ($length -le 0 -or $length -gt 20MB))) { $script:fetchFailures++; return $null }
        $stream = $response.Content.ReadAsStreamAsync($cancel.Token).GetAwaiter().GetResult()
        $output = [IO.MemoryStream]::new()
        $buffer = [byte[]]::new(65536)
        while (($n = $stream.ReadAsync($buffer,0,$buffer.Length,$cancel.Token).GetAwaiter().GetResult()) -gt 0) {
            $script:downloaded += $n
            if ($output.Length + $n -gt 20MB -or $script:downloaded -gt 128MB) { $script:fetchFailures++; return $null }
            $output.Write($buffer,0,$n)
        }
        $bytes = $output.ToArray()
        $extension = ImageExtension $bytes
        if (!$extension -or @{png='image/png';jpg='image/jpeg';webp='image/webp'}[$extension] -cne $mime) { $script:fetchFailures++; return $null }
        return ,$bytes
    } catch {
        $script:fetchFailures++
        return $null
    } finally {
        if ($output) { $output.Dispose() }
        if ($stream) { $stream.Dispose() }
        if ($response) { $response.Dispose() }
        $cancel.Dispose()
        $client.Dispose()
    }
}
$references = 0
function ImportImage($Url) {
    if (!$Url) { return $null }
    $key = ImageKey ([string]$Url)
    if (!$key) { [void]$missing.Add('[unsupported image URL]'); return $null }
    if ($resolved.ContainsKey($key) -and $resolved[$key]) { return $resolved[$key] }
    if (!$resolved.ContainsKey($key) -and $images.ContainsKey($key)) {
        foreach ($entry in ($images[$key] | Sort-Object Length -Descending)) {
            try { $bytes = ReadBody $entry } catch { continue }
            $extension = ImageExtension $bytes
            if (!$extension) { continue }
            $resolved[$key] = StoreImage $bytes $extension
            return $resolved[$key]
        }
    }
    $bytes = FetchImage ([string]$Url)
    if ($bytes) {
        $resolved[$key] = StoreImage $bytes (ImageExtension $bytes)
        [void]$missing.Remove($key)
        $script:fetched++
        return $resolved[$key]
    }
    [void]$missing.Add($key)
    $resolved[$key] = $null
    return $null
}
function Color($Value) {
    if ($Value -is [string] -and $Value -cmatch '^#[A-Fa-f0-9]{3,8}$') { return $Value }
    return $null
}
$ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$posts = @(
    foreach ($post in $rawPosts) {
        $id = SafeId (Field $post 'id')
        if (!$ids.Add($id)) { throw 'Duplicate post ID' }
        $type = [string](Field $post 'type')
        if ($type -cnotin @('pic','text','music')) { throw 'Unsupported post type' }
        $author = Field $post 'author'
        $cover = Field $post 'coverParams'
        $display = Field $post 'displayParams'
        $coverParams = @{}
        if ($cover) {
            $coverParams.backgroundUrl = ImportImage (Field $cover 'backgroundUrl')
            foreach ($k in @('textColor','gradientColor')) {
                $v = Color (Field $cover $k)
                if ($v) { $coverParams[$k] = $v }
            }
            foreach ($k in @('fontSize','maskRange','maskOpacity','backgroundBlur')) {
                $v = Field $cover $k
                if ($v -is [ValueType] -and $v -isnot [bool] -and [double]::IsFinite([double]$v)) {
                    $coverParams[$k] = [double]$v
                }
            }
            $coordinate = Field $cover 'coordinateText'
            if ($coordinate -is [string]) { $coverParams.coordinateText = SafeText $coordinate }
        }
        $displayParams = @{}
        foreach ($k in @('authorNameColor','detailAuthorNameColor')) {
            $v = Color (Field $display $k)
            if ($v) { $displayParams[$k] = $v }
        }
        $assets = @(
            foreach ($asset in @((Field $post 'assets'))) {
                if ((Field $asset 'type') -cne 'image') { continue }
                $url = ImportImage (Field $asset 'url')
                $w = Field $asset 'width'; $h = Field $asset 'height'
                @{ type = 'image'; url = $url; width = if ($w -is [ValueType] -and $w -gt 0 -and $w -le 32768) { [int]$w } else { $null }; height = if ($h -is [ValueType] -and $h -gt 0 -and $h -le 32768) { [int]$h } else { $null } }
            }
        )
        @{
            id = $id; type = $type; title = SafeText (Field $post 'title'); content = SafeText (Field $post 'content')
            author = @{ name = SafeText (Field $author 'name'); avatar = ImportImage (Field $author 'avatar') }
            coverUrl = ImportImage (Field $post 'coverUrl'); assets = $assets
            coverAspectRatio = if (($ratio = Field $post 'coverAspectRatio') -is [ValueType] -and $ratio -isnot [bool] -and [double]::IsFinite([double]$ratio) -and [double]$ratio -gt 0) { [double]$ratio } else { $null }
            categories = @(foreach ($category in @((Field $post 'categories'))) { if ($null -ne $category) { SafeId $category } })
            coverParams = $coverParams; displayParams = $displayParams
        }
    }
)
$categories = @(
    if ($categoriesEntry) {
        $json = ReadJson $categoriesEntry
        if ((Field $json 'code') -ne 0) { throw 'Invalid categories response' }
        $categoryData = Field $json 'data'; $items = if ($categoryData -is [Collections.IDictionary]) { Field $categoryData 'categories' } else { $categoryData }
        foreach ($item in @($items)) {
            $id = Field $item 'id'; $order = Field $item 'sortOrder'
            if ($id -isnot [long] -or $id -le 0 -or $order -isnot [long]) { throw 'Invalid category' }
            @{ id = $id; name = SafeText (Field $item 'name'); sortOrder = $order }
        }
    }
)
$emojis = @{}
if ($emojisEntry) {
    $json = ReadJson $emojisEntry
    $map = Field (Field $json 'data') 'emojis'
    if ((Field $json 'code') -ne 0 -or $map -isnot [Collections.IDictionary]) { throw 'Invalid emojis response' }
    foreach ($code in $map.Keys) { $emojis[(SafeId $code)] = ImportImage $map[$code] }
}
$manifest = @{ posts = $posts; categories = $categories; emojis = $emojis }
if ($old) {
    if (@(Field $old 'categories').Count -gt $categories.Count -or
        ((Field $old 'emojis') -is [Collections.IDictionary] -and (Field $old 'emojis').Count -gt $emojis.Count)) {
        throw 'Refusing to replace a manifest with more category or emoji information'
    }
    $oldImageCount = [regex]::Matches((ConvertTo-Json -InputObject $old -Depth 40), '"media/[A-Za-z0-9_.-]+"').Count
    $newImageCount = [regex]::Matches((ConvertTo-Json -InputObject $manifest -Depth 40), '"media/[A-Za-z0-9_.-]+"').Count
    if ($oldImageCount -gt $newImageCount) { throw 'Refusing to replace a manifest with more available image references' }
}
$temp = CheckedPath (Join-Path $Destination ('.manifest-' + [guid]::NewGuid().ToString('N') + '.tmp'))
try {
    [IO.File]::WriteAllText($temp, (ConvertTo-Json -InputObject $manifest -Depth 40), [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($temp, $manifestPath, $true)
} finally { if (Test-Path -LiteralPath $temp) { [IO.File]::Delete($temp) } }
[pscustomobject]@{
    Posts = $posts.Count; ExcludedPrivate = $skippedPrivate; Pages = $seen.Count; Categories = $categories.Count; Emojis = $emojis.Count
    CachedImages = @($resolved.Values | Where-Object { $_ } | Sort-Object -Unique).Count
    PublicFetched = $fetched; PublicFetchFailed = $fetchFailures; MissingImageReferences = $missing.Count; CategoriesCached = [bool]$categoriesEntry; EmojisCached = [bool]$emojisEntry
    Manifest = $manifestPath
}
