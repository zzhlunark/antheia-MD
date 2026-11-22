# UI 截图探针：启动 antheia-md.exe，等它画出首帧后从屏幕 DC 截客户区存 PNG。
# 用法: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/ui-shot.ps1 -Out target/native-smoke/ui-before.png [-Exe path] [-Doc path] [-WaitMs 3000]
#
# 两个坑都踩过（见 AGENTS.md / 记忆）：
# - 必须 SetProcessDpiAwareness(2)，否则高 DPI 下右侧内容截不到，误判"不渲染"。
# - gpui 是 DirectX 渲染，窗口 DC 是空的，必须从屏幕 DC 截（与 src/screenshot.rs 同款结论）。
param(
    [string]$Out = "target/native-smoke/ui-shot.png",
    [string]$Exe = "target/debug/antheia-md.exe",
    [string]$Doc = "",
    [int]$WaitMs = 3000,
    # 可选：强制窗口几何（逻辑像素），并清掉持久化的最大化状态
    [Nullable[int]]$Width = $null,
    [Nullable[int]]$Height = $null
)

$ErrorActionPreference = "Stop"

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class UiShot {
    public delegate bool EnumWindowsProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern int GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("shcore.dll")] public static extern int SetProcessDpiAwareness(int v);
    public struct RECT { public int L; public int T; public int R; public int B; }
    public struct POINT { public int X; public int Y; }
    public static IntPtr Found;
    public static uint TargetPid;
    public static bool Callback(IntPtr h, IntPtr l) {
        uint pid;
        GetWindowThreadProcessId(h, out pid);
        if (pid == TargetPid && IsWindowVisible(h) && !IsIconic(h)) {
            RECT r;
            GetClientRect(h, out r);
            if (r.R - r.L > 200 && r.B - r.T > 200) { Found = h; return false; }
        }
        return true;
    }
}
"@

[UiShot]::SetProcessDpiAwareness(2) | Out-Null

# 视图模式是持久化的：上次实验可能留在分栏/阅读，显式回编辑视图（与 scroll-probe 同款）。
# 必须写**无 BOM** 的 UTF-8：PS5.1 的 Set-Content -Encoding UTF8 带 BOM，
# 会让 app 的 serde_json 解析失败、整套设置静默回退默认值。
$settingsPath = Join-Path $env:APPDATA "Antheia-MD\settings.json"
if (Test-Path $settingsPath) {
    try {
        $s = Get-Content $settingsPath -Encoding UTF8 | ConvertFrom-Json
        $s.view_mode = "edit"
        if ($Width -ne $null -and $Height -ne $null) {
            $s.window = @{ x = 60; y = 60; w = [single]$Width; h = [single]$Height; maximized = $false }
        }
        $json = $s | ConvertTo-Json -Depth 10
        [System.IO.File]::WriteAllText($settingsPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    } catch { }
}

$exePath = Resolve-Path $Exe
$args = @()
if ($Doc -ne "") { $args += (Resolve-Path $Doc).Path }
$proc = Start-Process -FilePath $exePath -ArgumentList $args -PassThru
try {
    Start-Sleep -Milliseconds $WaitMs
    [UiShot]::TargetPid = $proc.Id
    [UiShot]::Found = [IntPtr]::Zero
    [UiShot]::EnumWindows([UiShot+EnumWindowsProc]{ param($h, $l) [UiShot]::Callback($h, $l) }, [IntPtr]::Zero) | Out-Null
    if ([UiShot]::Found -eq [IntPtr]::Zero) { throw "没找到进程 $($proc.Id) 的主窗口" }

    $r = New-Object UiShot+RECT
    [UiShot]::GetClientRect([UiShot]::Found, [ref]$r) | Out-Null
    $p = New-Object UiShot+POINT
    [UiShot]::ClientToScreen([UiShot]::Found, [ref]$p) | Out-Null
    $w = $r.R - $r.L; $h = $r.B - $r.T

    Add-Type -AssemblyName System.Drawing
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($p.X, $p.Y, 0, 0, $bmp.Size)
    $g.Dispose()
    $fullOut = Join-Path (Get-Location) $Out
    $dir = Split-Path $fullOut
    if (!(Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
    $bmp.Save($fullOut, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Write-Output "saved $fullOut ($w x $h, pid $($proc.Id))"
} finally {
    if (!$proc.HasExited) { $proc.Kill() }
}
