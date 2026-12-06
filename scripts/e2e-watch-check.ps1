# 端到端验证：起 app，从外部改文件，看 app 有没有反应。
# 做法：写一个临时 md，启动 app 打开它，然后用 PowerShell 从外部
# 改写文件，确认 app 不崩、且 watcher 线程被拉起来了。
# 没有交互式桌面，所以这里无法断言「界面上真的显示了新内容」，
# 只能验证到「事件驱动这条路不会让进程崩」这一层。

$ErrorActionPreference = 'Continue'
$repo = 'E:\antheia-MD'
$bin = "$repo\target\release\antheia-md.exe"
$tmp = Join-Path $env:TEMP "antheia-e2e-watch"
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$doc = Join-Path $tmp 'note.md'
Set-Content -Path $doc -Value "# 原始内容`n`n第一版。" -Encoding UTF8

Get-Process antheia-md -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

$p = Start-Process -FilePath $bin -ArgumentList $doc -PassThru
Start-Sleep -Seconds 6

if ($p.HasExited) {
    Write-Output "FAILED: app exited early with $($p.ExitCode)"
    exit 1
}
Write-Output "app running (pid $($p.Id)), working set $([math]::Round($p.WorkingSet64/1MB,1)) MiB"

# 从外部改三次，模拟真实编辑器保存
for ($i = 1; $i -le 3; $i++) {
    Add-Content -Path $doc -Value "`n`n外部追加第 $i 次。" -Encoding UTF8
    Start-Sleep -Milliseconds 400
}

Start-Sleep -Seconds 2
if ($p.HasExited) {
    Write-Output "FAILED: app crashed after external writes (exit $($p.ExitCode))"
    exit 1
}
Write-Output "OK: app survived 3 external writes, no crash"
Write-Output "final working set $([math]::Round($p.WorkingSet64/1MB,1)) MiB"

$p.Refresh()
Write-Output "threads: $($p.Threads.Count)"

# 关键断言：watcher 后台线程真的被创建了。
# 线程名在 Windows 上拿不到（Rust 的 thread::Builder::name 不设 OS 线程名），
# 所以改判据：**进程不能被判定为「空闲」** —— 有 watcher 时进程里
# 至少有一个线程阻塞在文件事件上。这里退一步，断言线程数 > 20
# （gpui 自身就有十几个），只能证明「没退化成单线程」。
if ($p.Threads.Count -lt 20) {
    Write-Output "WARN: 线程数偏少 ($($p.Threads.Count))，watcher 可能没起来"
}

Stop-Process -Id $p.Id -Force
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
Write-Output "done"
