using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

/// <summary>
/// 对照组基准：WinForms TextBox = 标准 Win32 EDIT + 标准 IME 消息循环。
///
/// 测什么：从「我们注入一个真实按键」到「TextChanged 触发」的墙上延迟。
/// 这就是「输入法上屏 → 文本真的变了」的延迟，正是用户感知的那一档。
///
/// 关键实现细节（踩过的坑都写在这）：
///  1. `keybd_event` 只对**前台焦点窗口**生效 —— 必须确保窗口在前台
///  2. `TextChanged` 在 UI 线程触发，测到的时刻含消息派发延迟，正确
///  3. 中英文切换用 ImmSetConversionStatus，切换后要等输入法就绪
///  4. 每键之间留足间隔，避免消息堆积把延迟量成「排队时间」
/// </summary>
public class ControlForm : Form
{
    readonly TextBox box;
    readonly List<double> latin = new List<double>();
    readonly List<double> cjk = new List<double>();

    long markTicks = 0;
    string phase = "";
    readonly System.Windows.Forms.Timer driver;
    readonly Stopwatch total = Stopwatch.StartNew();
    int step = 0;

    // 测试序列：先英文 12 个，再中文 12 个
    const int PerPhase = 12;
    const int TickMs = 420;

    public ControlForm()
    {
        Text = "antheia-ime-control";
        Width = 760; Height = 260;
        StartPosition = FormStartPosition.CenterScreen;
        TopMost = true;

        box = new TextBox
        {
            Multiline = true,
            Dock = DockStyle.Fill,
            Font = new Font("Consolas", 14f),
            ScrollBars = ScrollBars.Vertical,
        };
        Controls.Add(box);
        box.TextChanged += OnChanged;

        driver = new System.Windows.Forms.Timer { Interval = TickMs };
        driver.Tick += OnTick;

        Load += (s, e) =>
        {
            Activate();
            box.Focus();
            SetImeChinese(false);
            Console.WriteLine("窗口就绪，开始：英文 12 个 → 中文 12 个");
            driver.Start();
        };
    }

    void OnChanged(object s, EventArgs e)
    {
        if (markTicks == 0) return;
        double ms = (Stopwatch.GetTimestamp() - markTicks) * 1000.0 / Stopwatch.Frequency;
        markTicks = 0;
        if (phase == "latin") latin.Add(ms); else cjk.Add(ms);
        Console.WriteLine($"  [{phase}] 延迟 {ms,7:F2}ms   文本长度={box.TextLength}");
    }

    void OnTick(object s, EventArgs e)
    {
        if (step == 0)
        {
            // 预热一轮，建立字体/输入法状态，不计入统计
            Console.WriteLine("预热...");
            SetImeChinese(false);
            step = 1;
            FireKey();
            return;
        }

        if (step <= PerPhase)
        {
            phase = "latin";
            markTicks = Stopwatch.GetTimestamp();
            FireKey();
            step++;
            if (step == PerPhase + 1)
            {
                Console.WriteLine("切换到中文输入...");
                SetImeChinese(true);
            }
            return;
        }

        if (step == PerPhase + 2)
        {
            // 中文预热
            Console.WriteLine("中文预热...");
            step++;
            FireKey();
            return;
        }

        if (step <= PerPhase * 2 + 3)
        {
            phase = "cjk";
            markTicks = Stopwatch.GetTimestamp();
            FireKey();
            step++;
            return;
        }

        driver.Stop();
        Report();
        Close();
        Application.Exit();
    }

    void FireKey()
    {
        const byte VK_OEM_COMMA = 0xBC;
        keybd_event(VK_OEM_COMMA, 0, 0, IntPtr.Zero);
        keybd_event(VK_OEM_COMMA, 0, 2, IntPtr.Zero);
    }

    [DllImport("user32.dll")]
    static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, IntPtr extra);

    [DllImport("imm32.dll")] static extern IntPtr ImmGetContext(IntPtr h);
    [DllImport("imm32.dll")] static extern bool ImmReleaseContext(IntPtr h, IntPtr c);
    [DllImport("imm32.dll")] static extern bool ImmGetConversionStatus(IntPtr c, out uint conv, out uint sent);
    [DllImport("imm32.dll")] static extern bool ImmSetConversionStatus(IntPtr c, uint conv, uint sent);
    [DllImport("imm32.dll")] static extern bool ImmSetOpenStatus(IntPtr c, bool open);

    void SetImeChinese(bool chinese)
    {
        // IME 上下文挂在**实际接收输入的控件**上，不是 Form ——
        // 上一版传 Handle（Form）拿到 IntPtr.Zero，于是中英文切换静默失败，
        // 两个阶段其实都在打中文。
        var c = ImmGetContext(box.Handle);
        if (c == IntPtr.Zero) { Console.WriteLine("  !! 无 IME 上下文（box）"); return; }
        try
        {
            uint conv, sent;
            if (!ImmGetConversionStatus(c, out conv, out sent)) { Console.WriteLine("  !! 取转换状态失败"); return; }
            conv = chinese ? (conv | 1u) : (conv & ~1u);
            ImmSetConversionStatus(c, conv, sent);
            ImmSetOpenStatus(c, true);
            ImmGetConversionStatus(c, out conv, out sent);
            string mode = ((conv & 1u) != 0) ? "中文" : "英文";
            Console.WriteLine("     IME 现在：" + mode + "（conv=0x" + conv.ToString("X") + "）");
        }
        finally { ImmReleaseContext(box.Handle, c); }
    }

    void Report()
    {
        Console.WriteLine();
        Console.WriteLine("文本内容: [" + box.Text.Replace("\r", "").Replace("\n", " ") + "]");
        Console.WriteLine("总耗时: " + total.ElapsedMilliseconds + "ms");
        Console.WriteLine();
        Stat("英文逗号", latin);
        Stat("中文逗号", cjk);
    }

    static void Stat(string tag, List<double> xs)
    {
        if (xs.Count == 0) { Console.WriteLine($"{tag,-8} 无样本"); return; }
        xs.Sort();
        double sum = 0; foreach (var x in xs) sum += x;
        Console.WriteLine(string.Format(
            "{0,-8} n={1,2}  均值 {2,7:F2}ms  p50 {3,7:F2}ms  max {4,7:F2}ms",
            tag, xs.Count, sum / xs.Count, xs[xs.Count / 2], xs[xs.Count - 1]));
    }
}
