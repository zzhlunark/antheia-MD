// 把 Windows 图标和 application manifest 资源交给链接器。
// manifest 声明 PerMonitorV2 DPI 感知、系统兼容性与公共控件版本。
// 优先使用预生成的 .res，缺少时调用资源编译器；按编译目标判断是否启用。

use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR 未设置"));
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR 未设置"));
    embed_legal_documents(&manifest_dir, &out_dir);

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

    let rc = manifest_dir.join("windows/antheia.rc");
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
                 没有它就无法把图标和 application manifest 嵌进 exe。\n\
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

/// 压缩嵌入法律材料，便携单文件版也能离线打开声明。
fn embed_legal_documents(manifest_dir: &Path, out_dir: &Path) {
    let root = manifest_dir.join("../..");
    let license = root.join("LICENSE");
    println!("cargo:rerun-if-changed={}", license.display());
    let license_text = std::fs::read_to_string(&license)
        .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", license.display()));
    let license_html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"light dark\"><title>Antheia-MD License</title><body><h1>Apache License</h1><pre>{}</pre></body></html>",
        escape_html(&license_text),
    );
    compress_file(out_dir, "LICENSE.html", license_html.as_bytes());

    let notices = root.join("THIRD-PARTY-NOTICES.html");
    println!("cargo:rerun-if-changed={}", notices.display());
    let contents = std::fs::read(&notices)
        .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", notices.display()));
    compress_file(out_dir, "THIRD-PARTY-NOTICES.html", &contents);
}

fn compress_file(out_dir: &Path, name: &str, contents: &[u8]) {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(contents).expect("压缩法律材料失败");
    let compressed = encoder.finish().expect("完成法律材料压缩失败");
    std::fs::write(out_dir.join(format!("{name}.gz")), compressed).expect("写入嵌入法律材料失败");
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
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
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).exists()))
        .unwrap_or(false)
}
