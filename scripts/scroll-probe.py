"""真机滚动溯源探针（无焦点依赖版）：
WM_CHAR 直投打字、WM_KEYDOWN 直投回车/退格 —— 不抢前台、不干扰用户。
环境变量 ANTHEIA_SCROLL_TRACE=1 由 subprocess env 直接注入。
跑完读 debug.log 的 SCROLL 行与 probe2.md 的编辑结果。
"""
import ctypes
import json
import os
import shutil
import subprocess
import time

user32 = ctypes.windll.user32
WM_CHAR, WM_KEYDOWN, WM_KEYUP = 0x102, 0x100, 0x101
VK_RETURN, VK_BACK = 0x0D, 0x08

WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

root = r"E:\antheia-MD\target\native-smoke"
os.makedirs(root, exist_ok=True)
doc_path = os.path.join(root, "shift-probe.md")

# 视图模式是持久化的 —— 上次实验可能留在分栏/阅读，显式回到编辑视图
settings_path = os.path.expandvars(r"%APPDATA%\Antheia-MD\settings.json")
try:
    with open(settings_path, encoding="utf-8") as f:
        settings = json.load(f)
    settings["view_mode"] = "edit"
    with open(settings_path, "w", encoding="utf-8") as f:
        json.dump(settings, f, ensure_ascii=False, indent=2)
except FileNotFoundError:
    pass

env = dict(os.environ, ANTHEIA_SCROLL_TRACE="1")
proc = subprocess.Popen(
    [r"E:\antheia-MD\target\debug\antheia-md.exe", doc_path],
    env=env,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)

hwnd = None


def enum_cb(h, _l):
    global hwnd
    pid = ctypes.c_uint()
    user32.GetWindowThreadProcessId(h, ctypes.byref(pid))
    if pid.value == proc.pid:
        buf = ctypes.create_unicode_buffer(256)
        user32.GetWindowTextW(h, buf, 256)
        if "Antheia" in buf.value:
            hwnd = h
            return False
    return True


for _ in range(50):
    time.sleep(0.1)
    if proc.poll() is not None:
        raise SystemExit("exe 提前退出")
    user32.EnumWindows(WNDENUMPROC(enum_cb), None)
    if hwnd:
        break
if not hwnd:
    raise SystemExit("没找到 Antheia 窗口")

time.sleep(1.5)  # 等首帧与折行上报稳定


def send_char(ch):
    user32.SendMessageW(hwnd, WM_CHAR, ord(ch), 0)
    time.sleep(0.02)


def send_key(vk):
    user32.SendMessageW(hwnd, WM_KEYDOWN, vk, 0)
    time.sleep(0.03)
    user32.SendMessageW(hwnd, WM_KEYUP, vk, 0)
    time.sleep(0.05)


for _ in range(4):
    send_key(0x28)  # VK_DOWN 到图片块下方的末行
send_key(0x23)      # VK_END 行尾
time.sleep(0.2)
for ch in "X":
    send_char(ch)
send_key(VK_RETURN)
time.sleep(0.4)
for ch in "after enter":
    send_char(ch)
for _ in range(3):
    send_key(VK_BACK)
time.sleep(2.0)  # 自动保存（默认 1200ms）

proc.terminate()
time.sleep(0.5)

log = os.path.expandvars(r"%APPDATA%\Antheia-MD\debug.log")
print("=== SCROLL 行（最近 40 条）===")
if os.path.exists(log):
    with open(log, encoding="utf-8", errors="replace") as f:
        lines = [l for l in f.read().splitlines() if "SCROLL" in l]
    for line in lines[-40:]:
        print(line)
    print(f"=== 共 {len(lines)} 条 SCROLL ===")
else:
    print("debug.log 不存在 —— 打点未触发（env 没传到？）")

print("=== probe2.md 尾部 ===")
with open(doc_path, encoding="utf-8") as f:
    print("".join(f.readlines()[-6:]))
