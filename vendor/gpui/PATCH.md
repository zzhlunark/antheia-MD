# GPUI 0.2.2 本地补丁

| 位置 | 改动与保留原因 |
|---|---|
| `src/platform/windows/directx_renderer.rs` | 内嵌 HLSL 并用 `D3DCompile` 从内存编译，避免运行时读编译机上的路径。`[profile.release]` 保持 `debug-assertions = true`，让无 Windows SDK 的机器可以跳过 `fxc.exe`。 |
| `src/platform/windows/events.rs` | 转发 `WM_IME_ENDCOMPOSITION`，让输入框清掉组字区间，避免取消组字后编辑快捷键继续被输入法吃掉。 |
| `src/platform/windows/events.rs` / `src/platform/windows/window.rs` | 实现 `update_ime_position`（原为空）：`invalidate_character_coordinates` 推来的光标矩形经 `ImmSetCompositionWindow` / `ImmSetCandidateWindow` 生效。上游只在 `WM_IME_STARTCOMPOSITION` 时问一次位置，组字中滚动、缩放、折行后候选窗停在旧位置。 |
| `src/platform/windows/events.rs` / `src/window.rs` | 用 `WM_NCHITTEST` 的坐标命中真正的标题栏拖拽区，不使用上一帧鼠标的位置。 |
| `src/elements/div.rs` / `src/platform/windows/tooltip.rs` | `anchored_tooltip` 在真实控件命中范围下方定位。Windows 使用不激活、鼠标可穿透的原生窗口，避免虚拟列表、工具栏或应用窗口裁切；其他后端在窗口最上层绘制。 |
| `src/text_system/line.rs` / `src/text_system/line_layout.rs` | `WrappedLine::with_inline_objects` 让公式等对象参与字形位置、行高和折行，保留原始字节区间供选区和光标使用。 |
| `Cargo.toml` | `image` 只开 BMP/GIF/ICO/JPEG/PNG/WebP，不引入 AVIF 编码器。与工作区的依赖声明保持一致。 |

Windows 应用需要嵌入 ComCtl32 v6 manifest，资源处理见 `crates/antheia-app/build.rs`。
