param([string]$Executable = "$PSScriptRoot/../target/debug/antheia-md.exe", [switch]$Blocks)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NativeSmoke {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, IntPtr extra);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int z, bool repaint);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int z, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int command);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    private delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr l);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] private static extern bool AttachThreadInput(uint first, uint second, bool attach);
    [DllImport("user32.dll")] private static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr h, System.Text.StringBuilder title, int length);
    public static IntPtr FindWindow(int processId) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (pid != processId) return true;
            var title = new System.Text.StringBuilder(256);
            GetWindowText(h, title, title.Capacity);
            if (title.ToString().Contains("Antheia")) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static void Focus(IntPtr h) {
        uint pid;
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        uint current = GetCurrentThreadId();
        if (foreground != 0 && foreground != current) AttachThreadInput(current, foreground, true);
        try { BringWindowToTop(h); SetForegroundWindow(h); }
        finally { if (foreground != 0 && foreground != current) AttachThreadInput(current, foreground, false); }
    }
    public static uint ForegroundProcess() { uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid; }
}
'@
[NativeSmoke]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
$smokeName = if ($Blocks) { 'blocks-smoke' } else { 'native-smoke' }
$smokeRoot = [System.IO.Path]::GetFullPath("$PSScriptRoot/../target/$smokeName")
New-Item -ItemType Directory -Path $smokeRoot -Force | Out-Null
$testAppData = Join-Path $smokeRoot ('profile-' + [Guid]::NewGuid().ToString('N'))
$settingsDir = Join-Path $testAppData 'Antheia-MD'
New-Item -ItemType Directory -Path $settingsDir -Force | Out-Null
[IO.File]::WriteAllText((Join-Path $settingsDir 'settings.json'), '{"autosave":false,"check_updates":false,"auto_update":false}')
$fixture = Join-Path $smokeRoot 'editor.md'
$fixtureName = if ($Blocks) { 'blocks-smoke.md' } else { 'editor-smoke.md' }
Copy-Item -LiteralPath "$PSScriptRoot/../tests/fixtures/$fixtureName" -Destination $fixture -Force
$bitmap = New-Object System.Drawing.Bitmap 320, 120
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.Clear([System.Drawing.Color]::White)
$graphics.FillRectangle([System.Drawing.Brushes]::Crimson, 10, 10, 90, 100)
$graphics.FillRectangle([System.Drawing.Brushes]::SeaGreen, 110, 10, 90, 100)
$graphics.FillRectangle([System.Drawing.Brushes]::RoyalBlue, 210, 10, 90, 100)
$bitmap.Save((Join-Path $smokeRoot 'sample.png'))
$graphics.Dispose()
$bitmap.Dispose()
$originalAppData = $env:APPDATA
$originalForeground = [NativeSmoke]::GetForegroundWindow()
$clipboardBackup = New-Object System.Windows.Forms.DataObject
$originalClipboardText = $null
$originalClipboardData = [System.Windows.Forms.Clipboard]::GetDataObject()
if ($originalClipboardData) {
    if ($originalClipboardData.GetDataPresent([System.Windows.Forms.DataFormats]::UnicodeText)) {
        $originalClipboardText = $originalClipboardData.GetData([System.Windows.Forms.DataFormats]::UnicodeText)
    }
    foreach ($format in $originalClipboardData.GetFormats($false)) {
        try {
            $data = $originalClipboardData.GetData($format, $false)
            if ($null -ne $data) { $clipboardBackup.SetData($format, $false, $data) }
        } catch { }
    }
}
try {
    $env:APPDATA = $testAppData
    $app = Start-Process -FilePath ([System.IO.Path]::GetFullPath($Executable)) -ArgumentList ('"' + $fixture + '"') -PassThru -RedirectStandardError (Join-Path $smokeRoot 'stderr.log')
} finally {
    $env:APPDATA = $originalAppData
}
try {
    $handle = [IntPtr]::Zero
    for ($i = 0; $i -lt 150; $i++) {
        Start-Sleep -Milliseconds 100
        $app.Refresh()
        if ($app.HasExited) { throw 'Application exited before opening a window.' }
        $handle = [NativeSmoke]::FindWindow($app.Id)
        if ($handle -ne [IntPtr]::Zero) { break }
    }
    if ($handle -eq [IntPtr]::Zero) { throw 'No application window.' }
    [NativeSmoke]::SetWindowPos($handle, [IntPtr](-1), 80, 80, 1024, 900, 0x0040) | Out-Null
    Start-Sleep -Milliseconds 300
    [NativeSmoke]::Focus($handle)
    Start-Sleep -Milliseconds 300
    function Ensure-Focus([string]$action) {
        if ([NativeSmoke]::ForegroundProcess() -ne $app.Id) {
            [NativeSmoke]::Focus($handle)
            Start-Sleep -Milliseconds 100
        }
        if ([NativeSmoke]::ForegroundProcess() -ne $app.Id) {
            throw "Test window lost focus before $action. Expected pid=$($app.Id), actual pid=$([NativeSmoke]::ForegroundProcess()) handle=$([NativeSmoke]::GetForegroundWindow())"
        }
    }
    function Send-Key([string]$keys) {
        Ensure-Focus "key input '$keys'"
        [System.Windows.Forms.SendKeys]::SendWait($keys)
        Start-Sleep -Milliseconds 150
    }
    function Send-Text([string]$value) {
        Ensure-Focus 'text input'
        [System.Windows.Forms.Clipboard]::SetText($value)
        [System.Windows.Forms.SendKeys]::SendWait('^v')
        Start-Sleep -Milliseconds 150
    }
    function Click-WindowPoint([int]$x, [int]$y) {
        Ensure-Focus 'button click'
        $rect = New-Object NativeSmoke+Rect
        [NativeSmoke]::GetWindowRect($handle, [ref]$rect) | Out-Null
        [NativeSmoke]::SetCursorPos(($rect.Left + $x), ($rect.Top + $y)) | Out-Null
        Start-Sleep -Milliseconds 50
        [NativeSmoke]::mouse_event(0x0002, 0, 0, 0, [IntPtr]::Zero)
        [NativeSmoke]::mouse_event(0x0004, 0, 0, 0, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 250
    }
    function Capture([string]$name) {
        $rect = New-Object NativeSmoke+Rect
        [NativeSmoke]::GetWindowRect($handle, [ref]$rect) | Out-Null
        $image = New-Object System.Drawing.Bitmap ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top)
        $draw = [System.Drawing.Graphics]::FromImage($image)
        $draw.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $image.Size)
        $image.Save((Join-Path $smokeRoot $name))
        $draw.Dispose()
        $image.Dispose()
    }
    function Cycle-Mode {
        Ensure-Focus 'mode change'
        # 视图模式按钮已从标题栏移进第二栏（两栏布局重做），不能再用
        # 「右上一角」的坐标去点 —— 那个位置现在是窗口控制按钮。
        # Ctrl+E 是同一个 toggle_view 动作的键盘入口，与布局解耦。
        [System.Windows.Forms.SendKeys]::SendWait('^e')
        Start-Sleep -Milliseconds 250
    }
    if ($Blocks) {
        # 块渲染检查只向本进程窗口发送消息，不模拟全局快捷键。
        Start-Sleep -Milliseconds 1800
        Capture 'blocks-top.png'
        $position = [IntPtr]((400 -shl 16) -bor 500)
        [NativeSmoke]::SendMessage($handle, 0x200, [IntPtr]::Zero, $position) | Out-Null
        Start-Sleep -Milliseconds 200
        $wheel = [IntPtr]((-2400 -shl 16))
        [NativeSmoke]::SendMessage($handle, 0x20A, $wheel, $position) | Out-Null
        Start-Sleep -Milliseconds 700
        Capture 'blocks-bottom.png'
        [NativeSmoke]::MoveWindow($handle, 100, 100, 520, 620, $true) | Out-Null
        Start-Sleep -Milliseconds 700
        Capture 'blocks-narrow.png'
        Write-Output "BLOCKS_RENDER_OK pid=$($app.Id) artifacts=$smokeRoot"
        return
    }
    Capture 'initial.png'
    Cycle-Mode
    Cycle-Mode
    Start-Sleep -Milliseconds 1600
    Capture 'read-desktop.png'
    Cycle-Mode
    # 三次循环后视图停在**阅读模式**。替换是「改文档」的动作，阅读模式
    # 下 open_search 会把 replace 关掉（is_editable 守卫 —— 编辑器的正确
    # 行为），查找/替换测试前显式回编辑视图。
    Send-Key '^1'
    Send-Key '^f'
    Send-Text 'paragraph'
    Start-Sleep -Milliseconds 400
    Send-Key '{ENTER}'
    Capture 'search-desktop.png'
    Send-Key '^h'
    Start-Sleep -Milliseconds 500
    Send-Key '{TAB}'
    Send-Text 'section'
    Click-WindowPoint 865 180
    Start-Sleep -Milliseconds 400
    Capture 'replace-desktop.png'
    Send-Key '{ESC}'
    Send-Key '^s'
    Start-Sleep -Milliseconds 1600
    $saved = Get-Content -LiteralPath $fixture -Raw
    if ($saved.Contains('paragraph')) { throw 'Replace all did not replace all three matches.' }
    if (-not $saved.Contains('section')) { throw 'Replacement text missing.' }
    Send-Key '^z'
    Send-Key '^s'
    Start-Sleep -Milliseconds 1600
    $saved = Get-Content -LiteralPath $fixture -Raw
    if (-not $saved.Contains('paragraph')) { throw 'One-step undo did not restore replacements.' }
    [NativeSmoke]::MoveWindow($handle, 100, 100, 520, 620, $true) | Out-Null
    Send-Key '^h'
    Start-Sleep -Milliseconds 400
    Capture 'replace-narrow.png'
    Send-Key '{ESC}'
    Send-Key '^{END}'
    Capture 'end-before-input.png'
    Send-Key '{ENTER}'
    Send-Text '- item'
    Send-Key '{ENTER}'
    Send-Text 'next'
    Capture 'list-input.png'
    Send-Key '^s'
    Start-Sleep -Milliseconds 1600
    $saved = Get-Content -LiteralPath $fixture -Raw
    if ($saved -notmatch '- item\r?\n- next') { throw 'Smart list continuation failed.' }
    Capture 'list-saved.png'
    $app.Refresh()
    Write-Output "SMOKE_OK pid=$($app.Id) rss_mb=$([Math]::Round($app.WorkingSet64 / 1MB, 1)) artifacts=$smokeRoot"
    # Ctrl+W 关掉最后一个标签的**设计行为**是"换成一张白纸"（tabs.rs
    # close_tab 的注释；main.rs 也写着"新窗口永远是白纸"），进程不退。
    # 早先这里等进程退出 —— 那是白纸语义引入之前的旧预期。
    Send-Key '^w'
    Start-Sleep -Milliseconds 600
    $app.Refresh()
    if ($app.HasExited) { throw 'Closing the last tab should show a blank tab, not exit.' }
    Capture 'after-last-close.png'
} finally {
    if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    try {
        if ($null -ne $originalClipboardText) {
            [System.Windows.Forms.Clipboard]::SetText([string]$originalClipboardText)
        } elseif ($clipboardBackup.GetFormats($false).Count -gt 0) {
            [System.Windows.Forms.Clipboard]::SetDataObject($clipboardBackup, $true)
        }
    } catch {
        Write-Warning "Could not restore the original clipboard contents: $($_.Exception.Message)"
    }
    if ($originalForeground -ne [IntPtr]::Zero) {
        [NativeSmoke]::Focus($originalForeground)
    }
}
