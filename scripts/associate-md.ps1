# 安装 + 关联 .md —— 把「双击 .md」指向本程序
#
# ## 为什么是「安装 + 关联」两步
#
# 关联目标若是 cargo 的构建产物路径（target\release\...），一次
# `cargo clean` 就把关联打成死链。所以先复制一份到稳定目录
# （%LOCALAPPDATA%\Programs\Antheia-MD），关联指那里；以后每次出
# 新 release 重跑本脚本即可（覆盖复制 + 关联自检）。
#
# ## Windows 的限制（诚实版）
#
# 「默认应用」由 UserChoice 哈希保护，任何脚本都不能改写它（防劫持）。
# 但本机常见形态是：UserChoice 的 ProgId = `Applications\antheia-md.exe`
# （当初在「打开方式」里按文件名关联时 Windows 记下的）。这种形态下
# **改这个 ProgID 的打开命令就等于换了默认应用** —— 不碰 UserChoice，
# 双击立即指向新 exe。脚本会自动探测并走这条路；探测不到再注册
# 新 ProgID 进「打开方式」列表，提示一次手动选择。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/associate-md.ps1
#   powershell ... -Exe "D:\某处\antheia-md.exe"   # 不装到稳定目录，直接关联该路径
#
# 卸载：删 HKCU:\Software\Classes\Applications\antheia-md.exe 与
# HKCU:\Software\Classes\Antheia.Markdown，再删安装目录。

param(
    # 空 = 用本项目 target/release 的产物并复制到稳定目录
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"
$classes = "HKCU:\Software\Classes"

# ── 1. 定位 exe（并默认安装到稳定目录）──────────────────────
if (-not $Exe) {
    $built = Join-Path $PSScriptRoot "..\target\release\antheia-md.exe"
    if (-not (Test-Path $built)) {
        Write-Host "找不到构建产物：$built" -ForegroundColor Red
        Write-Host "先 cargo build -p antheia-app --release，或用 -Exe 指定。"
        exit 1
    }
    $installDir = Join-Path $env:LOCALAPPDATA "Programs\Antheia-MD"
    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    $Exe = Join-Path $installDir "antheia-md.exe"
    Copy-Item $built $Exe -Force
    Write-Host "已安装到稳定目录：$Exe" -ForegroundColor Green
}
else {
    $Exe = [System.IO.Path]::GetFullPath($Exe)
    if (-not (Test-Path $Exe)) { Write-Host "找不到 $Exe" -ForegroundColor Red; exit 1 }
}

# ── 2. 探测现有 UserChoice，优先改写 Applications 形态 ───────
$choice = Get-ItemProperty `
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.md\UserChoice" `
    -ErrorAction SilentlyContinue
$progIdOfChoice = $choice.ProgId

$repainted = $false
if ($progIdOfChoice -eq "Applications\antheia-md.exe") {
    # 现有默认就是「按文件名关联的本程序」：改它的打开命令即可换版本。
    # （正是本机踩过的形态：指向了桌面上的旧测试副本。）
    $cmd = New-Item -Path "$classes\Applications\antheia-md.exe\shell\open\command" -Force
    New-ItemProperty -Path $cmd.PSPath -Name "(Default)" `
        -Value "`"$Exe`" `"%1`"" -PropertyType String -Force | Out-Null
    Write-Host "已把默认应用（$progIdOfChoice）的打开命令改指到：$Exe" -ForegroundColor Green
    Write-Host "双击 .md 立即生效；如果资源管理器还开旧实例，重启一次 explorer。"
    $repainted = $true
}

# ── 3. 无论如何都注册命名 ProgID（进「打开方式」列表备用）────
$root = New-Item -Path "$classes\Antheia.Markdown" -Force
New-ItemProperty -Path $root.PSPath -Name "(Default)" -Value "Antheia-MD Markdown 文档" -PropertyType String -Force | Out-Null
$cmd2 = New-Item -Path "$classes\Antheia.Markdown\shell\open\command" -Force
New-ItemProperty -Path $cmd2.PSPath -Name "(Default)" -Value "`"$Exe`" `"%1`"" -PropertyType String -Force | Out-Null
$icon = New-Item -Path "$classes\Antheia.Markdown\DefaultIcon" -Force
New-ItemProperty -Path $icon.PSPath -Name "(Default)" -Value "`"$Exe`",0" -PropertyType String -Force | Out-Null
$owl = "$classes\.md\OpenWithProgids"
New-Item -Path $owl -Force | Out-Null
New-ItemProperty -Path $owl -Name "Antheia.Markdown" -Value ([byte[]]@()) -PropertyType None -Force | Out-Null

if (-not $repainted) {
    Write-Host ""
    Write-Host "注册完成。当前 .md 的默认应用是：$progIdOfChoice" -ForegroundColor Yellow
    if (-not $progIdOfChoice) { Write-Host "（尚未设置默认）" }
    Write-Host "设为默认需一次手动点击（UserChoice 哈希保护，脚本不能代做）：" -ForegroundColor Yellow
    Write-Host "  右键任意 .md → 打开方式 → 选择其他应用 → Antheia-MD → 勾「始终」。"
}
