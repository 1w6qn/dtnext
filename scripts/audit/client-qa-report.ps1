function Get-Attempts($Ledger) {
    $attempts = [ordered]@{}
    foreach ($event in $Ledger.events) {
        $d = $event.data
        if ($event.kind -eq 'new') { continue }
        $id = $d.attemptId
        if ($event.kind -in 'begin','blocked') {
            $attempts[$id] = [ordered]@{
                attemptId=$id; id=$d.id; status='blocked'; state='ready'; next=0
                routes=@(); unknownRouteHashes=@(); events=@(); findings=@(); baseline=$null
                spec=$d['spec']; started=$event.utc; updated=$event.utc; lastSeq=$event.seq
            }
        }
        $a = $attempts[$id]
        $a.events += $event.seq
        $a.updated = $event.utc
        $a.lastSeq = $event.seq
        switch ($event.kind) {
            'arm' { $a.state='armed'; $a.baseline=$d.baseline }
            'observe' {
                $a.status='observed'
                $a.routes += $d.routes
                $a.unknownRouteHashes += $d.unknownRouteHashes
                $a.state=$d.result
                $a.next++
                $a.baseline=$null
                if ($d.result -eq 'complete' -and !$a.findings.Count) { $a.status='pass' }
            }
            'abort' { $a.state=$d.result }
            'blocked' { $a.state='blocked'; $a.status='blocked' }
            'resolve' { $a.state='resolved' }
            'supplement' { if ($a.status -eq 'pass') { $a.status='observed' } }
        }
        foreach ($problem in $d['findings']) {
            if ($problem -match '^(business|ui)\.mismatch|^unity\.|^network\.(count\.|status\.|order$)') { $a.status='fail' }
            $a.findings += [ordered]@{
                seq=$event.seq; utc=$event.utc; step=$d['step']; problem=$problem
                event=$Ledger.manifest[$event.seq-1]
            }
        }
    }
    $attempts
}

function Get-Evidence($Attempts) {
    foreach ($a in $Attempts.Values) {
        [pscustomobject]@{ id=$a.id; status=$a.status; routes=$a.routes; unknownRouteHashes=$a.unknownRouteHashes }
    }
}

function New-Report($Attempts) {
    $fixture = $context.mode -eq 'fixture'
    $rows = @(Get-Evidence $Attempts)
    $actual = if (!$fixture) { $rows }
    $coverage = Get-ClientQaCoverage -Plan $plan -Evidence @($actual | Where-Object { $_ })
    $issues = [ordered]@{}
    $timeline = @($Attempts.Values | ForEach-Object {
        $a=$_
        foreach ($f in $a.findings) {
            [pscustomobject]@{ attempt=$a; finding=$f; seq=$f.seq }
        }
    } | Sort-Object seq -Stable)
    foreach ($item in $timeline) {
        $a = $item.attempt
        $f = $item.finding
        $key = Get-Digest ('qa1|'+$a.id+'|'+$f.step+'|'+$f.problem)
        if (!$issues[$key]) {
            $issues[$key]=[ordered]@{
                fingerprint=$key; id=$a.id; priority=$cases[$a.id].priority; problem=$f.problem; step=$f.step
                category=($f.problem -split '\.')[0]; first=$f.utc; last=$f.utc; occurrences=@(); retests=@()
            }
        }
        $issue=$issues[$key]
        $issue.last=$f.utc
        $issue.occurrences += [ordered]@{
            attemptId=$a.attemptId; utc=$f.utc; event=$f.event; seq=$f.seq; specSha256=$a.spec['specSha256']
        }
    }
    foreach ($issue in $issues.Values) {
        $first = $issue.occurrences[0]
        $issue.retests = @(foreach ($a in $Attempts.Values) {
            if ($a.status -ne 'blocked' -and $a.id -eq $issue.id -and $a.events[0] -gt $first.seq) {
                [ordered]@{
                    attemptId=$a.attemptId; status=$a.status; seq=$a.events[0]
                    sameSpec=$a.spec['specSha256'] -ceq $first.specSha256
                    recurred=$a.attemptId -in $issue.occurrences.attemptId
                }
            }
        })
    }
    $results = if ($fixture) { Get-ClientQaCoverage -Plan $plan -Evidence $rows } else { $coverage }
    $queue = @(foreach ($result in $results.cases) {
        if ($result.status -eq 'pass') { continue }
        $case = $cases[$result.id]
        [ordered]@{ id=$result.id; priority=$case.priority; group=$case.group; status=$result.status; dependsOn=$case.dependsOn }
    })
    $summary = [ordered]@{
        runId=$context.runId; mode=$context.mode; identity=$context
        eventManifest=@($ledger.manifest); head=$ledger.prev; uncommitted=@([IO.Directory]::GetFiles($Root,'*.part')).Count
        attempts=@($Attempts.Values); issues=@($issues.Values | Sort-Object { $_.priority },{ $_.first })
        unresolved=@($Attempts.Values | Where-Object { $_.state -in 'armed','quarantine' } | ForEach-Object { $_.attemptId })
        reviewQueue=@($queue | Sort-Object { $_.priority },{ $_.group } -Stable); nativeCoverage=$coverage
    }
    if ($fixture) { $summary.fixtureOnly=$results }
    $body = Convert-JsonLine $summary
    $path = Join-Path $Root ('report.'+(Get-Digest $body)+'.json')
    if ([IO.File]::Exists($path)) {
        if ([IO.File]::ReadAllText((Get-LocalPath $path)) -cne $body) { throw '既有报告摘要不符。' }
    } else { Write-Atomic $path $body }
    [pscustomobject]@{
        file=$path; mode=$context.mode; native=$coverage.totals; attempts=$Attempts.Count
        issues=$issues.Count; unresolved=$summary.unresolved; uncommitted=$summary.uncommitted
    }
}
