<p align="center">
  <img src="crates/antheia-app/assets/logo.png" width="96" alt="Antheia-MD">
</p>

<h1 align="center">Antheia-MD</h1>

<p align="center">一个轻量的 Markdown 编辑器，边写边看排版效果。</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License"></a>
</p>

<p align="center">中文 · <a href="README.en.md">English</a></p>

![Antheia-MD 欢迎页](docs/images/welcome.png)

## 主要功能

**所见即所得。** 光标所在的那一段显示 Markdown 源码，其他地方直接显示排版后的效果，不用另开预览窗口。

![光标所在的段落显示源码](docs/images/reveal.png)

**直接编辑表格。** 在单元格里输入，Tab 跳到下一格，右键可以增删行列，不用手动对齐竖线。

![编辑表格](docs/images/table.png)

**公式、流程图、代码高亮。** 支持 LaTeX 公式（行内和独立成行）、Mermaid 流程图，以及常见编程语言的代码高亮。

![公式与流程图](docs/images/rich.png)

**不容易丢内容。** 自动保存，写入时先写临时文件再替换，程序意外退出后可以找回没保存的内容。文件原来的编码和换行符，保存后保持不变。

## 占用

界面直接在 CPU 上绘制。Windows 版提供单文件 exe，macOS 版提供通用应用包，Linux 版支持 x86_64 和 ARM64 原生构建。

- 打开一篇上万字的长文档，内存占用约 20～30 MB。

## 说明
完全本地使用，**唯一需要联网的是检查更新**。

## 技术栈

- **Rust 2024** 原生程序，不使用 WebView。Linux 版使用系统图形库和字体配置。
- **界面**：基于 [cpui](https://github.com/DEEIX-AI/cpui)，CPU 软件渲染，不用 WebView 或 Electron。
- **文本**：[ropey](https://github.com/cessen/ropey) 存储正文，编辑时只重新解析、排版改动的那几块，长文档打字也不卡。
- **解析**：[pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark)，支持 CommonMark 和 GFM，另外补上公式、Mermaid、提示块、pandoc 表格等扩展。
- **排版**：自己写的排版器，公式和流程图都由它直接绘制。

代码结构见 [架构说明](docs/ARCHITECTURE.md)。

## 下载

在 [Releases](https://github.com/zzhlunark/antheia-MD/releases) 页面下载：

- `Antheia-MD-setup-<版本>.exe` 是 Windows 安装版，可以顺便关联 `.md` 文件。
- `antheia-md.exe` 是 Windows 免安装版，放在任意目录直接运行。
- `Antheia-MD-<版本>-macos-universal.dmg` 是 macOS 通用测试版，打开后将应用拖入 Applications。也提供 ZIP 应用包。
- `Antheia-MD-<版本>-linux-x86_64.tar.gz` 是 Linux x86_64 glibc 原生包。另有 AppImage、Debian/Ubuntu `.deb` 和 glibc 2.39 及更新系统使用的 `.rpm`。

Linux ARM64（aarch64）构建提供 tar.gz 和 Debian/Ubuntu `.deb`，文件名使用 `linux-aarch64`，从下一版本开始加入正式发行附件。

macOS 通用包包含 Intel 与 Apple Silicon 架构，已在 Intel macOS 虚拟机中验证基本编辑流程，Apple Silicon 仍待实机验证。包尚未公证，首次打开可能出现系统安全提示。

Windows 默认开启静默更新。macOS 当前通过下载新包手动升级。设置和恢复数据在 Windows 上保存在 `%APPDATA%\Antheia-MD`，macOS 上保存在 `~/Library/Application Support/Antheia-MD`。

Linux 包需要系统图形库、Fontconfig、字体和 glibc 2.35 或更新版本。RPM 需要 glibc 2.39 或更新版本。AppImage 在没有 FUSE 时可用 `--appimage-extract-and-run`。X11 会话可直接访问系统剪贴板；Wayland 会话通过 XWayland 使用剪贴板。GitHub Release 不再单独上传 LICENSE、NOTICE 和 THIRD-PARTY-NOTICES.html，发行包内仍保留这些文件，程序也可从「关于」页离线打开声明。

想从源码构建或参与开发，请看 [贡献指南](CONTRIBUTING.md)。

## 许可证

本项目使用 [Apache License 2.0](LICENSE)，可以自由使用、修改和分发，包括商用和闭源。「Antheia-MD」这个名字和图标不在授权范围内：如果你发布修改版，请换个名字，也别让人以为是官方版本，详见 [NOTICE](NOTICE)。

## 致谢

排版和语法高亮最早移植自 [Winc](https://github.com/DEEIX-AI/Winc)，界面基于 [cpui](https://github.com/DEEIX-AI/cpui)，两者都来自 DEEIX AI，感谢他们。

也感谢这些开源项目：
[pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark)、
[ropey](https://github.com/cessen/ropey)、
[resvg](https://github.com/linebender/resvg)、
[image](https://github.com/image-rs/image)、
[encoding_rs](https://github.com/hsivonen/encoding_rs)、
[chardetng](https://github.com/hsivonen/chardetng)、
[notify](https://github.com/notify-rs/notify)、
[similar](https://github.com/mitsuhiko/similar)、
[pinyin](https://github.com/mozillazg/rust-pinyin)、
[Lucide](https://lucide.dev)。
