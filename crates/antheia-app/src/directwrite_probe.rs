//! Windows DirectWrite 探针。**诊断用，跑完即退。**
//!
//! ## 为什么需要它
//!
//! gpui 初始化文本系统失败时，错误是这么报的：
//!
//! ```text
//! Error creating DirectWriteTextSystem
//! ```
//!
//! 就这一句，看不出病因。因为 gpui 用了 `anyhow` 的 `.context()`，然后
//! `err.to_string()` **只取最外层 context**，把真正的 HRESULT 丢掉了。
//!
//! 而 `DirectWriteTextSystem::new()` 里连续有七八步都可能失败，
//! 光看这句话无法区分：
//!
//! | 步骤 | 最低系统要求 |
//! |---|---|
//! | `DWriteCreateFactory` | Windows 7 |
//! | QI 成 `IDWriteFactory5` | Windows 10 1607 (build 14393) |
//! | `CreateInMemoryFontFileLoader` | Windows 10 1703 (build 15063) |
//! | `RegisterFontFileLoader` | Windows 10 1703 |
//! | `CreateFontSetBuilder` | Windows 10 1607 |
//!
//! gpui 0.2.2 直接把 `IDWriteFactory5` 当成必有，所以**在 Windows 8.1 或
//! Windows 10 1509 上必然起不来**，而且报错还看不出原因。
//!
//! 这个探针逐级试一遍，把每一步的 HRESULT 和系统版本都打出来，
//! 一次运行就能定位。
//!
//! 结果同时写到 exe 同目录的 `directwrite-probe.log`。

use std::fmt::Write as _;

// 路径与 gpui 自己的 direct_write.rs 保持一致（windows-rs 0.57）
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory5, DWRITE_FACTORY_TYPE_SHARED,
};

pub fn run() {
    let mut log = String::new();
    let mut say = |s: &str| {
        let _ = writeln!(log, "{s}");
        eprintln!("[probe] {s}");
    };

    say("=== Antheia-MD · DirectWrite 探针 ===");

    // ── 1. 系统版本 ────────────────────────────────────
    unsafe {
        use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        if GetVersionExW(&mut info).is_ok() {
            say(&format!(
                "系统版本: {}.{}",
                info.dwMajorVersion, info.dwMinorVersion
            ));
            say("（注：build 号需要 RtlGetVersion 才能取，GPUI 的硬门槛是 Win10 1703）");
        } else {
            say("取系统版本失败（不影响后续判断）");
        }
    }

    // ── 2. dwrite.dll 在不在 ───────────────────────────
    unsafe {
        let dll = std::ffi::CString::new("dwrite.dll").unwrap();
        use windows::core::PCSTR;
        use windows::Win32::System::LibraryLoader::LoadLibraryA;
        let h = LoadLibraryA(PCSTR(dll.as_ptr() as *const u8));
        match h {
            Ok(_) => say("dwrite.dll: 已加载"),
            Err(e) => {
                say(&format!("dwrite.dll: 加载失败 {e:?} —— 这台机器缺 DirectWrite"));
                finish(&log);
                return;
            }
        }
    }

    // ── 3. 能不能创建 factory ──────────────────────────
    let factory: windows::core::Result<IDWriteFactory5> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) };
    let factory = match factory {
        Ok(f) => {
            say("DWriteCreateFactory: 成功");
            f
        }
        Err(e) => {
            say(&format!("DWriteCreateFactory: 失败 HRESULT={:#x} ({e:?})", e.code().0 as u32));
            say("  → 这一步失败说明 DirectWrite 本身不可用（系统太老，或被精简）");
            finish(&log);
            return;
        }
    };

    // ── 4. QI 到 IDWriteFactory5 ───────────────────────
    // 上面的 `DWriteCreateFactory` 已经隐含了一次 QI，
    // 能走到这里就说明 IDWriteFactory5 存在（即 Win10 1607+）。
    say("IDWriteFactory5: 可用（说明系统 ≥ Windows 10 1607）");

    // ── 5. 逐个试 gpui 后面会调的方法 ──────────────────
    unsafe {
        match factory.CreateInMemoryFontFileLoader() {
            Ok(_) => say("CreateInMemoryFontFileLoader: 成功（系统 ≥ Win10 1703）"),
            Err(e) => {
                say(&format!(
                    "CreateInMemoryFontFileLoader: 失败 HRESULT={:#x}  ← 很可能就是这一环",
                    e.code().0 as u32
                ));
                say("  → 需要 Windows 10 1703 (build 15063) 及以上");
            }
        }
    }
    unsafe {
        let loader = match factory.CreateInMemoryFontFileLoader() {
            Ok(l) => l,
            Err(_) => {
                finish(&log);
                return;
            }
        };
        match factory.RegisterFontFileLoader(&loader) {
            Ok(()) => say("RegisterFontFileLoader: 成功"),
            Err(e) => say(&format!(
                "RegisterFontFileLoader: 失败 HRESULT={:#x}",
                e.code().0 as u32
            )),
        }
    }
    unsafe {
        match factory.CreateFontSetBuilder() {
            Ok(_) => say("CreateFontSetBuilder: 成功"),
            Err(e) => say(&format!(
                "CreateFontSetBuilder: 失败 HRESULT={:#x}",
                e.code().0 as u32
            )),
        }
    }
    unsafe {
        let mut collection = None;
        match factory.GetSystemFontCollection(false, &mut collection, true) {
            Ok(()) => match collection {
                Some(c) => {
                    let n = unsafe { c.GetFontFamilyCount() };
                    say(&format!("GetSystemFontCollection: 成功（{n} 个字体族）"));
                }
                None => say("GetSystemFontCollection: 返回了 null"),
            },
            Err(e) => say(&format!(
                "GetSystemFontCollection: 失败 HRESULT={:#x}",
                e.code().0 as u32
            )),
        }
    }
    unsafe {
        let builder = match factory.CreateFontSetBuilder() {
            Ok(b) => b,
            Err(_) => {
                finish(&log);
                return;
            }
        };
        match builder.CreateFontSet() {
            Ok(set) => match factory.CreateFontCollectionFromFontSet(&set) {
                Ok(_) => say("CreateFontSet + CreateFontCollectionFromFontSet: 成功"),
                Err(e) => say(&format!(
                    "CreateFontCollectionFromFontSet: 失败 HRESULT={:#x}",
                    e.code().0 as u32
                )),
            },
            Err(e) => say(&format!(
                "CreateFontSet: 失败 HRESULT={:#x}",
                e.code().0 as u32
            )),
        }
    }

    say("=== 探针结束：若上面全部成功，问题不在 DirectWrite 本身 ===");
    finish(&log);
}

fn finish(log: &str) {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let p = dir.join("directwrite-probe.log");
        if let Err(e) = std::fs::write(&p, log) {
            eprintln!("[probe] 写日志失败：{e}");
        } else {
            eprintln!("[probe] 日志已写入 {}", p.display());
        }
    }
}

/// HRESULT 的人类可读解释。只列我们真可能碰到的几个。
#[allow(dead_code)]
fn explain(hr: windows::core::HRESULT) -> &'static str {
    match hr.0 as u32 {
        0x80004005 => "E_NOTIMPL —— 接口在这个系统版本上不存在（通常就是版本太老）",
        0x80070006 => "E_HANDLE —— COM 接口版本不支持",
        0x80070032 => "ERROR_NOT_SUPPORTED",
        0x80070057 => "E_INVALIDARG",
        _ => "",
    }
}
