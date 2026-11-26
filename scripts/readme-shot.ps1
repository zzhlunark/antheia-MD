param(
    [string]$Exe = "$PSScriptRoot/../target/release/antheia-md.exe",
    [string]$OutDir = "$PSScriptRoot/../docs/screenshots",
    [int]$Width = 1280,
    [int]$Height = 820,
    [string]$DemoDoc = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ReadmeShot {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref Point p);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    private delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr l);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr h, System.Text.StringBuilder title, int length);
    public struct Point { public int X; public int Y; }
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
}
'@
[ReadmeShot]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

$shotRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("antheia-md-readme-shots-" + [Guid]::NewGuid().ToString("N"))
$settingsDir = Join-Path $shotRoot "Antheia-MD"
$docDir = "C:\Users\Public\Antheia"
New-Item -ItemType Directory -Path $settingsDir, $docDir, $OutDir -Force | Out-Null

$recents = @(
    @{ path = (Join-Path $docDir "占位文档.md"); opened_at = 1764100000; cursor = 0; scroll = 0.0 },
    @{ path = (Join-Path $docDir "antheia.md"); opened_at = 1764099000; cursor = 0; scroll = 0.0 },
    @{ path = (Join-Path $docDir "roadmap.md"); opened_at = 1764098000; cursor = 0; scroll = 0.0 },
    @{ path = (Join-Path $docDir "meeting-notes.md"); opened_at = 1764097000; cursor = 0; scroll = 0.0 },
    @{ path = (Join-Path $docDir "draft.md"); opened_at = 1764096000; cursor = 0; scroll = 0.0 }
)

$settings = [ordered]@{
    autosave = $false
    sidebar_tab = "outline"
    font_size = 16.0
    check_updates = $false
    dark_theme = $true
    sidebar = $true
    view_mode = "edit"
    show_file_extensions = $false
    recent = $recents
}
$json = $settings | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText((Join-Path $settingsDir "settings.json"), $json, (New-Object System.Text.UTF8Encoding($false)))

$sampleDocs = [ordered]@{
    "占位文档.md" = "# 占位文档`n`n这是一篇用于展示界面的示例文档。`n"
    "antheia.md" = "# Antheia`n`n一个占位首页示例。`n"
    "roadmap.md" = "# Roadmap`n`n- 短期计划`n- 长期计划`n"
    "meeting-notes.md" = "# 会议记录`n`n占位内容。`n"
    "draft.md" = "# 草稿`n`n占位内容。`n"
}
foreach ($name in $sampleDocs.Keys) {
    [System.IO.File]::WriteAllText((Join-Path $docDir $name), $sampleDocs[$name], (New-Object System.Text.UTF8Encoding($false)))
}

function Capture([IntPtr]$handle, [string]$path) {
    $rect = New-Object ReadmeShot+Rect
    [ReadmeShot]::GetClientRect($handle, [ref]$rect) | Out-Null
    $origin = New-Object ReadmeShot+Point
    [ReadmeShot]::ClientToScreen($handle, [ref]$origin) | Out-Null
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    $image = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($image)
    $graphics.CopyFromScreen($origin.X, $origin.Y, 0, 0, $image.Size)
    $graphics.Dispose()
    $image.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $image.Dispose()
    Write-Output "saved $path ($width x $height)"
}

function Focus-Window([IntPtr]$handle, [int]$processId) {
    [ReadmeShot]::SetForegroundWindow($handle) | Out-Null
    Start-Sleep -Milliseconds 250
    if ([ReadmeShot]::GetForegroundWindow() -ne $handle) {
        throw "Test window lost focus. Expected pid=$processId."
    }
}

function Show-Welcome {
    param([IntPtr]$Handle, [int]$ProcessId)
    Focus-Window $Handle $ProcessId
    [System.Windows.Forms.SendKeys]::SendWait("^w")
    Start-Sleep -Milliseconds 900
}

$originalAppData = $env:APPDATA
$process = $null
try {
    $env:APPDATA = $shotRoot
    $process = Start-Process -FilePath (Resolve-Path $Exe).Path -PassThru
    $handle = [IntPtr]::Zero
    for ($i = 0; $i -lt 100; $i++) {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
        if ($process.HasExited) { throw "Application exited before opening a window." }
        $handle = [ReadmeShot]::FindWindow($process.Id)
        if ($handle -ne [IntPtr]::Zero) { break }
    }
    if ($handle -eq [IntPtr]::Zero) { throw "No application window." }

    Show-Welcome $handle $process.Id
    Capture $handle (Join-Path $OutDir "welcome.png")

    if ($DemoDoc) {
        $process.Kill()
        $process.WaitForExit()
        $process = Start-Process -FilePath (Resolve-Path $Exe).Path -ArgumentList ('"' + (Resolve-Path $DemoDoc).Path + '"') -PassThru
        $handle = [IntPtr]::Zero
        for ($i = 0; $i -lt 100; $i++) {
            Start-Sleep -Milliseconds 100
            $process.Refresh()
            if ($process.HasExited) { throw "Application exited before opening the demo window." }
            $handle = [ReadmeShot]::FindWindow($process.Id)
            if ($handle -ne [IntPtr]::Zero) { break }
        }
        if ($handle -eq [IntPtr]::Zero) { throw "No demo application window." }
        Focus-Window $handle $process.Id
        Start-Sleep -Milliseconds 900
        Capture $handle (Join-Path $OutDir "rich-content.png")
    }
} finally {
    if ($process -and !$process.HasExited) { $process.Kill() }
    $env:APPDATA = $originalAppData
    if (Test-Path $shotRoot) { Remove-Item -LiteralPath $shotRoot -Recurse -Force }
}
