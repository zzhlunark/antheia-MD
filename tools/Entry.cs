using System;
using System.Text;

/// <summary>
/// 入口。
///   probe.exe inject &lt;pid&gt; &lt;hwnd&gt; &lt;count&gt; &lt;zh|en&gt;  —— 驱动 antheia 打中英文逗号
///   probe.exe control                               —— WinForms TextBox 对照组
/// </summary>
public static class Entry
{
    [STAThread]
    public static void Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        string mode = args.Length > 0 ? args[0] : "control";

        if (mode == "control")
        {
            System.Windows.Forms.Application.EnableVisualStyles();
            System.Windows.Forms.Application.SetCompatibleTextRenderingDefault(false);
            System.Windows.Forms.Application.Run(new ControlForm());
            return;
        }

        if (mode == "inject")
        {
            if (args.Length < 5) { Console.WriteLine("用法: probe inject <pid> <hwnd> <count> <zh|en>"); return; }
            Inject.Run(uint.Parse(args[1]), (IntPtr)long.Parse(args[2]), int.Parse(args[3]), args[4] == "zh");
            return;
        }

        Console.WriteLine("未知模式: " + mode);
    }
}
