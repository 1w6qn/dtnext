#Requires -Version 7.2
# 仅从本地文件生成验收计划。入口、数值与版本由当次原生测试另行取证。
# client-qa.catalog.json v1: cases 按依赖顺序排列。id 对应一条业务分支，group 为
# 可共用准备工作的场景，dependsOn 才是硬依赖。routes 为必须逐一命中的「方法 路径」；
# steps 是原生界面操作提示，不是自动重放命令。assertions 用从零开始的下标绑定到执行步骤。
# 同一次尝试中每项断言都应分别得到业务、界面两方面的预期依据和实测证据。
Set-StrictMode -Version Latest

function Read-QaSource([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    [pscustomobject]@{
        text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes).TrimStart([char]0xfeff)
        hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    }
}

function Get-QaExclusion([string]$Path) {
    switch -CaseSensitive -Regex ($Path) {
        '^/admin(/|$)' { return '管理接口，不属于玩家路径' }
        '^/(pay/|shop/[^/]*Cash)' { return '支付、订单与现金商品不进入本地 UI 测试' }
        '^/(captcha|auth|online)/|^/user/(auth|authenticateUserIdentity|bindBirthday|bindNickName|changePassword|changePhone|changePhoneCheck|checkIdCard|login|loginBySmsCode|register|sendSmsCode|updateAgreement|v1/guestLogin)$' {
            return '身份、账号或平台服务，不使用外部服务或真实身份'
        }
        '^/(survey|share)/|/(report|multiUploadClientLog)$|^/pixelArt/review$' { return '外部互动、举报、审核或日志上送' }
    }
    return $null
}

function Assert-QaStrings($List, [string]$Field, [int]$Minimum = 1) {
    if ($List -isnot [array] -or $List.Count -lt $Minimum) { throw "缺少数组或条目不足: $Field" }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($s in $List) {
        if ($s -isnot [string] -or [string]::IsNullOrWhiteSpace($s) -or !$seen.Add($s)) {
            throw "非法或重复条目: $Field"
        }
    }
}

# 只排序待查工作，不生成预期或执行入口。名称用于提示观察重点，不能推断真实写入语义。
function Get-QaGapQueue($Game) {
    $queue = foreach ($row in $Game) {
        if ($row.caseIds.Count) { continue }
        $rank = 2
        $observe = '核对目标对象、可见性与独立读回，记录返回/刷新及延迟错误'
        if ($row.excludedReason) {
            $rank = 9
            $observe = '不操作：' + $row.excludedReason
        } elseif ($row.route -match ' /account/| /building/sync$|battle(Start|Finish|End)|/((create|settle|finish|giveUp|quit)Game|joinTeam|startMatch|queryMatch)$') {
            $rank = 0
            $observe = '按同一局或同一档追踪阶段、消耗、回调及重入，排查卡住、旧局回流和迟到结算'
        } elseif ($row.route -match 'reward|prize|claim|receive|delivery|purchase|shop|/buy|/sell|/sale|/upgrade|/use|/exchange|/unlock|/settle|/confirm|/remove|/delete|/decompose|/draw|gacha') {
            $rank = 1
            $observe = '按本期配置列出受保护项和逐项收支，写后独立读回，盯住重复到账与空成功'
        } elseif ($row.route -match '^GET |/(get|list|query|sync|read)') {
            $observe = '对照已知对象及空结果，检查顺序、缓存、页面解码和切换后的迟到回调'
        }
        $next = if ($row.excludedReason) { 'hold' }
            elseif ($row.history.uiDocs.Count) { 'verify-ui-lead' }
            elseif ($row.history.level -eq 'legacy-reference') { 'locate-ui' }
            else { 'verify-availability' }
        [pscustomobject]@{
            rank = $rank
            domain = $row.domain
            route = $row.route
            history = $row.history.level
            indexRecord = $row.history.indexRecord
            uiDocs = $row.history.uiDocs -join '; '
            next = $next
            observe = $observe
        }
    }
    $queue | Sort-Object -Property rank,domain,route -CaseSensitive -Culture 'en-US'
}

function Get-ClientQaPlan {
    $root = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
    $manifest = Read-QaSource "$root/contracts/endpoints.json"
    $spec = $manifest.text | ConvertFrom-Json
    if ($spec.version -ne 3) { throw '需复核新版契约清单结构。' }
    Assert-QaStrings $spec.files 'contracts/endpoints.json:files'
    $index = Read-QaSource "$root/docs/audit/client-route-index.csv"
    $catalog = Read-QaSource "$PSScriptRoot/client-qa.catalog.json"
    $book = $catalog.text | ConvertFrom-Json
    if ($book.version -ne 1 -or $book.cases -isnot [array] -or !$book.cases.Count) { throw '客户端用例目录为空或版本不符。' }

    # 历史表仅用于定位资料。不迁移旧结论、RVA、账号数据或运行参数。
    $legacy = [hashtable]::new([StringComparer]::Ordinal)
    $record = 0
    foreach ($row in ($index.text | ConvertFrom-Csv)) {
        $record++
        $key = "$($row.method) $($row.path)"
        if ($key -cnotmatch '^[A-Z]+ /[^\s?#]+$' -or $legacy.ContainsKey($key)) { throw '历史路由索引键无效或重复。' }
        $legacy[$key] = [pscustomobject]@{
            indexRecord = $record
            level = if ($row.native_pc_2_7_91_literal_references) { 'legacy-reference' } else { 'legacy-index' }
            uiDocs = @($row.evidence_refs -split ';\s*' | Where-Object { $_ -cmatch '^docs/audit/[a-zA-Z0-9-]+-client-route-ui-[0-9-]+\.md:\d+$' } | Sort-Object -Unique)
        }
    }
    if (!$legacy.Count) { throw '历史索引为空。' }
    $fingerprints = [Collections.Generic.List[string]]::new()
    $fingerprints.Add($manifest.hash)
    $byRoute = [hashtable]::new([StringComparer]::Ordinal)
    $inventory = @(foreach ($file in $spec.files) {
        if ($file -cnotmatch '^endpoints/([a-z0-9-]+)\.json$') { throw '非法契约分表名。' }
        $domain = $Matches[1]
        $source = Read-QaSource "$root/contracts/$file"
        $fingerprints.Add($source.hash)
        $routes = $source.text | ConvertFrom-Json -NoEnumerate
        if ($routes -isnot [array] -or !$routes.Count) { throw "空或非法分表: $file" }
        foreach ($endpoint in $routes) {
            $key = "$($endpoint.method) $($endpoint.path)"
            if ($key -cnotmatch '^[A-Z]+ /[^\s?#]+$' -or $byRoute.ContainsKey($key)) { throw "契约键重复或无效: $file" }
            $history = $legacy[$key]
            if ($null -eq $history) { $history = [pscustomobject]@{level='unindexed'; indexRecord=$null; uiDocs=@()} }
            $legacy.Remove($key)
            $byRoute[$key] = [pscustomobject]@{
                route = $key
                expectedStatus = $endpoint.status
                domain = $domain
                scope = if ($endpoint.path -cmatch '^/admin(/|$)') { 'admin' } else { 'game' }
                excludedReason = Get-QaExclusion $endpoint.path
                history = $history
                caseIds = @()
            }
            $byRoute[$key]
        }
    })
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $branches = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($case in $book.cases) {
        if ($case.id -cnotmatch '^[a-z][a-z0-9-]{0,95}$' -or $case.priority -cnotmatch '^P[0-3]$') { throw '非法用例标识或优先级。' }
        foreach ($name in 'title','branch','group','precondition') {
            if ($case.$name -isnot [string] -or [string]::IsNullOrWhiteSpace($case.$name)) { throw "用例 $($case.id) 缺少 $name" }
        }
        Assert-QaStrings $case.routes 'routes'
        Assert-QaStrings $case.steps 'steps'
        Assert-QaStrings $case.assertions 'assertions' 2
        Assert-QaStrings $case.dependsOn 'dependsOn' 0
        foreach ($dep in $case.dependsOn) {
            if (!$ids.Contains($dep)) { throw "依赖缺失或不在前序: $dep" }
        }
        if (!$ids.Add($case.id)) { throw "用例重复: $($case.id)" }
        foreach ($key in $case.routes) {
            $target = $byRoute[$key]
            if (!$target -or $target.excludedReason) { throw "用例 $($case.id) 指向已变更或不在范围内的路由: $key" }
            if (!$branches.Add("$key $($case.branch)")) { throw "业务分支重复: $key $($case.branch)" }
            $target.caseIds += $case.id
        }
    }
    $game = @($inventory.Where({$_.scope -eq 'game'}))
    [pscustomobject]@{
        version = $book.version
        contractsSha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::ASCII.GetBytes(($fingerprints -join '')))).ToLowerInvariant()
        catalogSha256 = $catalog.hash
        indexSha256 = $index.hash
        historyBaseline = 'PC 2.7.91 路由索引（含旧版线索，仅供定位，不计入本轮观察）'
        legacyOnly = @($legacy.Keys | Sort-Object -CaseSensitive)
        gapQueue = @(Get-QaGapQueue $game)
        totals = [pscustomobject]@{
            contracts = $inventory.Count
            game = $game.Count
            admin = $inventory.Count - $game.Count
            excludedGame = $game.Where({$_.excludedReason}).Count
            unindexedGame = $game.Where({$_.history.level -eq 'unindexed'}).Count
            domains = $spec.files.Count
            cases = $book.cases.Count
            plannedGame = $game.Where({$_.caseIds.Count}).Count
        }
        inventory = $inventory
        cases = $book.cases
    }
}

# 仅供 client-qa.ps1 在校验环境、原生来源和全部断言后汇总；不是外部证据导入接口。
# Evidence 每项是一次完整尝试 {id, status:pass|fail|observed|blocked, routes:string[],
# unknownRouteHashes?:string[]}。不得把不同尝试拼成一次通过；全量明细保留原始序号。
function Get-ClientQaCoverage {
    param(
        [Parameter(Mandatory)]$Plan,
        [AllowEmptyCollection()][object[]]$Evidence = @()
    )
    $states = [hashtable]::new([StringComparer]::Ordinal)
    foreach ($case in $Plan.cases) {
        $states[$case.id] = [pscustomobject]@{
            id=$case.id; status='unobserved'; attempts=@(); hasFailedAttempts=$false
        }
    }
    $hits = [hashtable]::new([StringComparer]::Ordinal)
    foreach ($row in $Plan.inventory) { $hits[$row.route] = @() }
    $unknown = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $number = 0
    foreach ($attempt in $Evidence) {
        $number++
        $state = $states[$attempt.id]
        if (!$state -or $attempt.status -cnotin 'pass','fail','blocked','observed' -or $attempt.routes -isnot [array]) {
            throw "尝试 $number 未绑定用例或格式错误。"
        }
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($key in $attempt.routes) {
            if (!$hits.ContainsKey($key)) { throw "尝试 $number 的路由不在契约中，未知路径只能提交哈希。" }
            if ($seen.Add($key)) { $hits[$key] += $number }
        }
        if ($attempt.PSObject.Properties['unknownRouteHashes'] -or
            ($attempt -is [Collections.IDictionary] -and $attempt.Contains('unknownRouteHashes'))) {
            foreach ($digest in $attempt.unknownRouteHashes) {
                if ($digest -notmatch '^[0-9a-f]{64}$') { throw "尝试 $number 的未知路由摘要非法。" }
                [void]$unknown.Add($digest.ToLowerInvariant())
            }
        }
        $case = $Plan.cases.Where({$_.id -ceq $attempt.id},'First')[0]
        $missing = @($case.routes.Where({!$seen.Contains($_)}))
        $unmet = @($case.dependsOn.Where({$states[$_].status -ne 'pass'}))
        $status = $attempt.status
        if ($status -eq 'pass' -and $missing.Count) { $status = 'observed' }
        if ($status -eq 'pass' -and $unmet.Count) { $status = 'blocked' }
        $state.status = $status
        if ($status -eq 'fail') { $state.hasFailedAttempts = $true }
        $state.attempts += [pscustomobject]@{
            ordinal=$number; status=$status; missingRoutes=$missing; unmetDependencies=$unmet
        }
    }
    $cases = @($Plan.cases | ForEach-Object { $states[$_.id] })
    $inventory = @(foreach ($row in $Plan.inventory) {
        $passed = @($row.caseIds.Where({$states[$_].status -eq 'pass'}))
        [pscustomobject]@{
            route = $row.route
            domain = $row.domain
            scope = $row.scope
            excludedReason = $row.excludedReason
            observedAttempts = $hits[$row.route]
            planned = $row.caseIds.Count -gt 0
            passedCaseIds = $passed
            allPlannedBranchesPassed = !$row.excludedReason -and $passed.Count -gt 0 -and $passed.Count -eq $row.caseIds.Count
        }
    })
    # 分母含不在本轮安全范围的玩家路由；经过或覆盖已列分支均不等于整条路由验收。
    $game = @($inventory.Where({$_.scope -eq 'game'}))
    $domains = @(foreach ($set in ($game | Group-Object domain)) {
        [pscustomobject]@{
            domain = $set.Name
            game = $set.Count
            excludedGame = $set.Group.Where({$_.excludedReason}).Count
            plannedGame = $set.Group.Where({$_.planned}).Count
            observedGame = $set.Group.Where({$_.observedAttempts.Count}).Count
            allPlannedBranchesPassed = $set.Group.Where({$_.allPlannedBranchesPassed}).Count
        }
    })
    $observed = $game.Where({$_.observedAttempts.Count}).Count
    [pscustomobject]@{
        totals = [pscustomobject]@{
            game = $game.Count
            admin = $Plan.totals.admin
            observedGame = $observed
            unobservedGame = $game.Count - $observed
            plannedGame = $Plan.totals.plannedGame
            unplannedGame = $game.Count - $Plan.totals.plannedGame
            excludedGame = $Plan.totals.excludedGame
            allPlannedBranchesPassed = $game.Where({$_.allPlannedBranchesPassed}).Count
            passedCases = $cases.Where({$_.status -eq 'pass'}).Count
            failedCases = $cases.Where({$_.status -eq 'fail'}).Count
            blockedCases = $cases.Where({$_.status -eq 'blocked'}).Count
            observedCases = $cases.Where({$_.status -eq 'observed'}).Count
            unobservedCases = $cases.Where({$_.status -eq 'unobserved'}).Count
            everFailedCases = $cases.Where({$_.hasFailedAttempts}).Count
        }
        cases = $cases
        domains = $domains
        inventory = $inventory
        unknownRouteHashes = @($unknown | Sort-Object)
    }
}

Export-ModuleMember -Function Get-ClientQaPlan, Get-ClientQaCoverage
