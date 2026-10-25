# .md 文件关联脚本 —— 把「打开方式」指向本程序的 release 产物
#
# 背景：Windows 上 .md 的默认打开程序可能还指着旧版软件。Windows 8 起，
# 「默认应用」受 UserChoice 哈希保护，任何脚本/程序都不能悄悄改默认
# （防劫持）；但把本程序**注册进「打开方式」列表**是完全允许的 HKCU
# 操作 —— 注册后你在资源管理器里右键 .md → 打开方式 → 选 Antheia-MD
# → 勾「始终」，一次点击完成默认切换。
#
# 用法（PowerShell，脚本自动定位 exe；也可 -Exe 显式指定）：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/associate-md.ps1
#   powershell ... -Exe "C:\别的路径\antheia-md.exe"
#
# 做三件事（全部 HKCU，无需管理员）：
#   1. 注册 ProgID `Antheia.Markdown`（图标 + 「"%1"」打开命令）
#   2. 把 ProgID 加进 .md 的 OpenWithProgids（进「打开方式」列表）
#   3. 打印设为默认的最后一步手动操作（系统限制，见上）
#
# 卸载：删除 HKCU:\Software\Classes\Antheia.Markdown，并把 .md 的
# OpenWithProgids 里同名值删掉即可。

param(
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"

if (-not $Exe) {
    # 默认用本项目 target/release 下的产物
    $Exe = Join-Path $PSScriptRoot "..\target\release\antheia-md.exe"
}
$Exe = [System.IO.Path]::GetFullPath($Exe)

if (-not (Test-Path $Exe)) {
    Write-Host "找不到 exe：$Exe" -ForegroundColor Red
    Write-Host "先构建（cargo build -p antheia-app --release）或用 -Exe 指定路径。"
    exit 1
}

$progId = "Antheia.Markdown"
$classes = "HKCU:\Software\Classes"

# 1. ProgID：打开命令 + 图标（用 exe 自带图标）
$root = New-Item -Path "$classes\$progId" -Force
New-ItemProperty -Path $root.PSPath -Name "(Default)" -Value "Antheia-MD Markdown 文档" -PropertyType String -Force | Out-Null
$cmd = New-Item -Path "$classes\$progId\shell\open\command" -Force
New-ItemProperty -Path $cmd.PSPath -Name "(Default)" -Value "`"$Exe`" `"%1`"" -PropertyType String -Force | Out-Null
$icon = New-Item -Path "$classes\$progId\DefaultIcon" -Force
New-ItemProperty -Path $icon.PSPath -Name "(Default)" -Value "`"$Exe`",0" -PropertyType String -Force | Out-Null

# 2. 进 .md 的「打开方式」列表
$md = "HKCU:\Software\Classes\.md\OpenWithProgids"
New-Item -Path $md -Force | Out-Null
New-ItemProperty -Path $md -Name $progId -Value ([byte[]]@()) -PropertyType None -Force | Out-Null

Write-Host "已注册：$progId → $Exe" -ForegroundColor Green
Write-Host ""
Write-Host "最后一步（系统限制，脚本不能代做）：" -ForegroundColor Yellow
Write-Host "  资源管理器 → 右键任意 .md → 打开方式 → 选择其他应用 →"
Write-Host "  选 Antheia-MD，勾选「始终使用此应用打开 .md 文件」。"
Write-Host ""
Write-Host "如果列表里没出现，注销/重启资源管理器一次（任务管理器结束 explorer 再新建）。"
