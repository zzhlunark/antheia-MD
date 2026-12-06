param(
    [string]$Log = "E:\antheia-MD\target\ime.log",
    [int]$Skip = 0
)

# 从 trace 里算「上屏 → 光标到位」的延迟。
#
# 判据：以 commit_done 为起点，找到之后第一个 dist=0.0 且**目标已改变**的
# caret_frame。只看 dist=0 不够 —— 上屏的第一帧 dist 还是 0（旧位置仍在
# 旧目标上），必须等目标跟上。

$lines = Get-Content $Log | Select-Object -Skip $Skip
$rows = @()
foreach ($l in $lines) {
    $f = $l -split "`t"
    $t = [long]$f[0]
    if ($f[1] -eq 'commit_done') {
        $rows += [pscustomobject]@{ kind = 'commit'; t = $t }
    } elseif ($f[1] -eq 'caret_frame' -and $f[2] -match 'target=\(([\d.-]+),([\d.-]+)\) now=\(([\d.-]+),([\d.-]+)\) dist=([\d.]+)') {
        $rows += [pscustomobject]@{
            kind = 'frame'
            t    = $t
            tx   = [double]$matches[1]
            nx   = [double]$matches[3]
            dist = [double]$matches[5]
        }
    }
}

$results = @()
for ($i = 0; $i -lt $rows.Count; $i++) {
    if ($rows[$i].kind -ne 'commit') { continue }
    $start = $rows[$i].t
    # 上屏后目标会变。先等目标变化，再等 dist 归零。
    $seenChange = $false
    $baseTarget = $null
    for ($j = $i + 1; $j -lt $rows.Count; $j++) {
        if ($rows[$j].kind -eq 'commit') { break }
        if ($rows[$j].kind -ne 'frame') { continue }
        if (-not $seenChange) {
            if ($baseTarget -eq $null) { $baseTarget = $rows[$j].tx }
            elseif ([math]::Abs($rows[$j].tx - $baseTarget) -gt 1.0) { $seenChange = $true }
            continue
        }
        if ($rows[$j].dist -le 0.0) {
            $results += [pscustomobject]@{ ms = ($rows[$j].t - $start) / 1000.0 }
            break
        }
    }
}

if ($results.Count -eq 0) { Write-Output "没有可用的样本"; exit }

$ms = $results | ForEach-Object { $_.ms } | Sort-Object
$avg = ($ms | Measure-Object -Average).Average
Write-Output ("样本 {0}  均值 {1:N1}ms  p50 {2:N1}ms  p95 {3:N1}ms  max {4:N1}ms" -f `
    $ms.Count, $avg, $ms[[int]($ms.Count * 0.5)], $ms[[int]($ms.Count * 0.95)], $ms[-1])
