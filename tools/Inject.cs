using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

/// <summary>
/// 向 antheia 注入「中文标点」与「英文标点」，并记录注入时刻。
///
/// ## 两条路径必须分开注入
///
/// 上一轮发现：`keybd_event` 发的 `,` 经输入法后**全部变成全角 `，`**
/// —— 所以用 keybd_event 永远测不到「英文标点」。
///
/// 本工具用两条明确不同的路径：
///
/// | 阶段 | 注入方式 | 实际走到的 app 代码 |
/// |---|---|---|
/// | 英文 | `PostMessage(WM_CHAR, ',')` | `handle_char_msg` → `replace_text_in_range` |
/// | 中文 | `keybd_event(VK_OEM_COMMA)` | IME 组字/上屏 → `replace_and_mark_text_in_range` / `replace_text_in_range` |
///
/// 中文那一路必须真的经过输入法，否则测不到用户遇到的那条路径。
///
/// ## 焦点
///
/// `WM_CHAR` 走 GPUI 的 `with_input_handler`，但**不需要**窗口在前台；
/// 而 `keybd_event` 走系统输入队列，**必须**前台 + 编辑区有焦点。
/// 所以两种阶段都先点击正文区。
/// </summary>
public static class Inject
{
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr p);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int L, T, R, B; }

    public delegate bool EnumProc(IntPtr h, IntPtr p);

    const uint WM_CHAR = 0x0102;
    const byte VK_OEM_COMMA = 0xBC;
    const byte VK_END = 0x23;
    const byte VK_CONTROL = 0x11;

    public static IntPtr FindMain(uint want)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, p) =>
        {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (pid != want || !IsWindowVisible(h)) return true;
            var sb = new StringBuilder(256);
            GetWindowTextW(h, sb, 256);
            if (sb.Length == 0) return true;
            found = h; return false;
        }, IntPtr.Zero);
        return found;
    }

    static void ClickInside(IntPtr h)
    {
        RECT r; GetWindowRect(h, out r);
        int cx = (r.L + r.R) / 2;
        int cy = r.T + (r.B - r.T) / 3;
        SetCursorPos(cx, cy);
        Thread.Sleep(100);
        mouse_event(0x0002, 0, 0, 0, IntPtr.Zero);
        Thread.Sleep(50);
        mouse_event(0x0004, 0, 0, 0, IntPtr.Zero);
        Thread.Sleep(250);
    }

    public static void Run(uint pid, IntPtr hwnd, int count, bool chinese)
    {
        var h = hwnd;
        BringWindowToTop(h);
        SetForegroundWindow(h);
        Thread.Sleep(400);
        ClickInside(h);

        // 先移动到文档末尾，保证有空间插入
        keybd_event(VK_CONTROL, 0, 0, IntPtr.Zero);
        keybd_event(VK_END, 0, 0, IntPtr.Zero);
        Thread.Sleep(50);
        keybd_event(VK_END, 0, 2, IntPtr.Zero);
        keybd_event(VK_CONTROL, 0, 2, IntPtr.Zero);
        Thread.Sleep(400);

        Console.WriteLine($"前台 = 0x{GetForegroundWindow().ToInt64():X} " +
                          (GetForegroundWindow() == h ? "✓" : "✗"));
        Console.WriteLine(chinese ? "=== 中文标点阶段（keybd_event → 输入法）==="
                                  : "=== 英文标点阶段（WM_CHAR 直投）===");

        var t = Stopwatch.StartNew();
        for (int i = 0; i < count; i++)
        {
            long at = t.ElapsedMilliseconds;
            if (chinese)
            {
                keybd_event(VK_OEM_COMMA, 0, 0, IntPtr.Zero);
                Thread.Sleep(5);
                keybd_event(VK_OEM_COMMA, 0, 2, IntPtr.Zero);
            }
            else
            {
                PostMessageW(h, WM_CHAR, (IntPtr)0x2C, (IntPtr)1);
            }
            Console.WriteLine($"注入 {i + 1,2} @ {at}ms");
            Thread.Sleep(400);
        }
        Console.WriteLine($"阶段结束 @ {t.ElapsedMilliseconds}ms");
    }
}
