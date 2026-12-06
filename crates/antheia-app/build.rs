// 把 application manifest 编成 .res 并交给链接器。
//
// 存在的唯一理由：没有 manifest，程序在 Windows 上根本起不来。
//
// gpui 从 comctl32.dll 导入 `TaskDialogIndirect`，而那个符号只存在于
// comctl32 v6（Side-by-side 公共控件集）里。v6 必须由应用 manifest 的
// `<dependency>` 声明才会被加载；不声明就绑到 legacy v5，于是报：
//
//     无法定位程序输入点 TaskDialogIndirect 于动态链接库 xxx.exe 上
//
// gpui 自带的 `resources/windows/gpui.rc` 本来干这个活，但它的 build.rs 用
// `#[cfg(target_os = "windows")]` 判断的是宿主而不是编译目标，
// 从 Linux 交叉编译时那一段被整个编译掉了。所以这里自己来一遍。
//
// 顺带的好处：manifest 里声明了 PerMonitorV2 DPI 感知，
// 高分屏上文字不再发虚（这也是 gpui 原 manifest 里的内容）。
//
// 只在目标平台是 Windows 且能找到 llvm-rc 时生效；其它情况静默跳过，
// 不影响 Linux/macOS 构建。

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=windows/antheia.rc");
    println!("cargo:rerun-if-changed=windows/antheia.manifest.xml");
    // 换图标必须重新链接。早先只盯 .rc：重新生成 antheia.res 后内容变了、
    // 路径没变，cargo 认为 bin 仍是最新的，链进去的还是旧图标 ——
    // 表现就是「ico 换了、exe 也重建了，图标却一直没变」。
    println!("cargo:rerun-if-changed=windows/antheia-icon.ico");
    println!("cargo:rerun-if-changed=windows/antheia.res");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR 未设置"),
    );
    let rc = manifest_dir.join("windows/antheia.rc");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR 未设置"));
    let res = out_dir.join("antheia.res");

    // 优先用仓库里预生成好的 .res。
    //
    // 为什么要有预生成这一步：资源编译器 llvm-rc 只有 Linux 上装了 clang 才有，
    // 而 Windows 那台机器没装 Windows SDK，既没有 rc.exe 也没有 llvm-rc。
    // .res 本身只是一段 COFF 资源数据，对链接器来说与平台无关，
    // 所以在 Linux 上生成一次、提交进仓库，两边都能用。
    let prebuilt = manifest_dir.join("windows/antheia.res");
    let res = if prebuilt.exists() {
        prebuilt
    } else {
        // 没有预生成版本时才现场编译（Linux 开发机上就是这个路径）
        let rc_bin = find_rc().unwrap_or_else(|| {
            panic!(
                "找不到资源编译器（llvm-rc 或 windres），也没有预生成的 antheia.res。\n\
                 没有它就无法把 manifest 嵌进 exe，程序在 Windows 上会因\n\
                 「无法定位程序输入点 TaskDialogIndirect」而无法启动。\n\
                 装一个：sudo apt install clang"
            )
        });
        let status = Command::new(&rc_bin)
            .arg("/fo")
            .arg(&res)
            .arg(&rc)
            // `.rc` 里写的资源路径是相对当前工作目录解析的，
            // 而 cargo 给 build script 的 cwd 是 crate 根目录。
            .current_dir(manifest_dir.join("windows"))
            .status()
            .unwrap_or_else(|e| panic!("运行 {rc_bin} 失败：{e}"));
        assert!(status.success(), "{rc_bin} 编译资源文件失败：{status}");
        res
    };

    // .res 直接喂给 lld-link（MSVC 链接器接受 .res 输入）
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

fn find_rc() -> Option<String> {
    // 优先 llvm-rc
    for name in ["llvm-rc", "llvm-rc-18", "llvm-rc-17"] {
        if which(name) {
            return Some(name.to_string());
        }
    }
    for name in ["x86_64-w64-mingw32-windres", "windres"] {
        if which(name) {
            return Some(name.to_string());
        }
    }
    // llvm 装在 /usr/lib/llvm-*/bin 下时不一定在 PATH 里
    for dir in ["/usr/lib/llvm-18/bin", "/usr/lib/llvm-17/bin"] {
        let p = Path::new(dir).join("llvm-rc");
        if p.exists() {
            return Some(p.display().to_string());
        }
    }
    None
}

fn which(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(name).exists())
        })
        .unwrap_or(false)
}
