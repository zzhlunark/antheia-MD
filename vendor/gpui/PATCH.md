# gpui 0.2.2 本地补丁

改了**四处**：

1. `directx_renderer.rs`：`build_shader_blob` 的**着色器加载方式**
   （交叉编译必需，见 §1）。
2. `events.rs`：补上 `WM_IME_ENDCOMPOSITION` 的转发（中文输入法必需，见 §2）。
3. `text_system/line.rs` / `line_layout.rs`：行内公式参与字形布局与折行（见 §3）。
4. `Cargo.toml`：`image` 依赖关掉 default features，只留
   `bmp/gif/ico/jpeg/png/webp`（体积瘦身；feature 是全图并集，
   与工作区 Cargo.toml 的同一刀配套，否则 avif→rav1e 白编进来。见 §4）。

---

## 1. 着色器从内存编译

## 为什么要改

gpui 的 **debug 构建**（也就是我们交叉编译 Windows 时唯一能用的构建，
原因见 `docs/PLAN.md` §六-2）**在运行时从磁盘上读 HLSL 源文件**：

```rust
// 上游原样
let shader_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    .join(&format!("src/platform/windows/{}", shader_name))
    .canonicalize()?;
...
D3DCompileFromFile(&HSTRING::from(shader_path.to_str().unwrap()), ...)
```

`CARGO_MANIFEST_DIR` 是**编译期**烤进二进制的常量。交叉编译时它是
**编译机**上的路径：

```text
/home/admin/.cargo/registry/src/rsproxy.cn-e3de039b2554c837/gpui-0.2.2/...
```

这个路径在目标机器（Windows）上根本不存在，于是：

1. `.canonicalize()?` 立刻返回 `Err`；
2. 失败发生在 `DirectWriteComponent::new()` 里的 `GPUState::new()`；
3. 往上冒泡时被包成 **`Error creating DirectWriteTextSystem`**；
4. 而 gpui 用 `err.to_string()` 打印 anyhow 错误，**只取最外层 context**，
   真正的 IO 错误被吞掉 —— 于是报错信息与病因**完全无关**，
   排查时会被直接带偏（我当时就先去查了 DirectWrite 的系统版本要求）。

结论：**debug 构建无法交叉编译**，只能在 Windows 上编译才能跑。

## 改了什么

- `D3DCompileFromFile` → **`D3DCompile`**（从内存编译，不碰文件系统）
- HLSL 源码用 `include_str!` 嵌进 exe
- HLSL 有一个 `#include "alpha_correction.hlsl"`，且没有嵌套，
  所以做一次文本拼接把 include 行展开即可，不需要实现 `ID3DInclude` 回调
- `pinclude` 参数是必填的（不是 `Option`），沿用上游那个
  `transmute(D3D_COMPILE_STANDARD_FILE_INCLUDE)` 的技巧；
  include 已经文本展开，它不会被调用

新增一个自由函数 `hlsl_source_with_includes_resolved`。

## 影响面

- **只影响 `#[cfg(debug_assertions)]` 分支**。release 构建走
  `include!(concat!(env!("OUT_DIR"), "/shaders_bytes.rs"))`（预编译好的
  DXIL），本次改动完全不影响。
- 编译出的着色器字节码与原来一致（同样 `vs_4_1` / `ps_4_1`、
  同样的 `D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION`）。
- Linux / macOS 构建完全不受影响（这段代码在 `cfg(target_os = "windows")` 里）。

## 什么时候可以删掉

gpui 把 debug 构建的着色器也改成从内存编译（或者把 `CARGO_MANIFEST_DIR`
换成嵌入的字符串常量）之后。

在那之前，Windows 上的构建产物只有这一份是可信的。

## 顺带一提

同一个「宿主判断而不是目标判断」的问题还造成过另外两个后果，
都在 `docs/PLAN.md` §六里记着：

- manifest 没嵌进去 → Windows 直接起不来（`TaskDialogIndirect` 找不到）
- release 着色器没预编译 → release 交叉编译根本走不通

---

## 2. 补上 `WM_IME_ENDCOMPOSITION` 的转发

## 为什么要改

gpui 的 Windows 后端用「视图报告了组字区间」来判断输入法是否正在组字：

```rust
// src/platform/windows/events.rs（上游原样）
let is_composing = self
    .with_input_handler(|input_handler| input_handler.marked_text_range())
    .flatten()
    .is_some();
if is_composing {
    translate_message(handle, wparam, lparam); // 把按键交给输入法
    return Some(0);
}
```

于是「组字结束了」这件事**必须**让视图知道，否则 `marked_text_range()`
会一直返回 `Some`，此后**所有按键**（Ctrl+Z、Ctrl+A、Delete……）
都被当成组字的一部分转交给输入法 —— 编辑器看起来像死了一样，只能关窗口。

上游只处理了「上屏」与「组字串变空」两条结束路径，
**漏掉了 `WM_IME_ENDCOMPOSITION`**：用户按 Esc 取消组字、或输入法在
切换/取消时，Windows 会发这条消息，而视图收不到任何通知。

## 改了什么

```rust
WM_IME_ENDCOMPOSITION => self.handle_ime_end_composition(),
```

```rust
/// **WM_IME_ENDCOMPOSITION**：组字结束（上屏、取消、焦点转移都会走这里）。
fn handle_ime_end_composition(&self) -> Option<isize> {
    self.with_input_handler(|input_handler| {
        input_handler.unmark_text();
    });
    Some(0)
}
```

`unmark_text` 是 `InputHandler` 的既有接口（macOS / Linux 早就在用），
只是 Windows 后端从没调用过它。

## 影响面

- 只影响 Windows 的 IME 路径；Linux / macOS 不受影响。
- 语义就是「组字结束」，上屏与取消都一致；重复调用是幂等的
  （视图侧 `unmark_text` 只是把 `marked` 清空）。

## 什么时候可以删掉

gpui 上游补上对 `WM_IME_ENDCOMPOSITION` 的处理之后。

---

## 3. 行内对象几何

`WrappedLine::with_inline_objects` 在已 shaping 的行中，为指定 UTF-8 区间
保留一个透明占位字形，移除剩余源码字形，并按对象宽度平移后续字形。
对象的 ascent / descent 进入行高，使用既有 wrapping 引擎重新生成折行边界。
公式图片由 app 层绘制，字节偏移、光标、点击及选区仍使用原始源码和同一份布局。

`LineLayout::compute_wrap_boundaries` 仅放宽为 `pub(super)`；不改变普通文本路径。
补丁适用于所有平台，不负责公式解析和缓存。上游提供带原始字节区间的行内
对象布局接口后，可以改用上游接口。

---

## 4. `image` 依赖关掉 default features

**2026-11-02 起。** gpui 对 `image` 的声明原本是裸 `version = "0.25.1"`，
默认拉起 `default-formats`（avif / exr / hdr / tiff / dds / pnm / qoi /
tga / farbfeld 全编进 exe）。其中最亏的是 **avif → ravif → rav1e**
（AV1 **编码器**，体积以 MB 计），而 gpui 与本应用都只编码 PNG。

改成 `default-features = false, features = ["bmp","gif","ico","jpeg","png","webp"]`，
与工作区 `Cargo.toml` 的声明一致（feature 是全图并集，两处必须同时改）。
gpui 代码里 `ImageFormat::Tiff` 等 match 分支不需要对应 feature 也能编译，
禁用的格式在运行时返回 `Unsupported` —— 剪贴板/文档里的 TIFF 是空想路径，
不值得为它保留编解码器。
