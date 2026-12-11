# Vendored 上游代码

本目录下的 `winc-*` crate 来自 [Winc](https://github.com/DEEIX-AI/Winc)（DEEIX-AI），
**Apache-2.0 License**，见 [`WINC-LICENSE`](./WINC-LICENSE) 与 [`WINC-NOTICE`](./WINC-NOTICE)。

- 来源仓库：<https://github.com/DEEIX-AI/Winc>
- 固定 commit：`d92e169e1ad59ee0512ce444d9adfd29a1ac541d`（dev 分支）
- 引入范围：`crates/` 下的 winc-core、winc-emoji、winc-syntax 共 3 个 crate
  （语法高亮与 emoji 表），源码原样保留（含各文件版权与许可证声明）。
- 预览、排版、渲染已由本仓库的 antheia-md、antheia-typeset、antheia-view 重写，
  其中移植自 Winc 的文件保留了原版权头；winc-preview、winc-typeset、winc-render、
  winc-backend、winc-i18n 不再引入。

## 本地改动

各 crate 的 `Cargo.toml` 由上游 workspace 继承形式（`*.workspace = true`）
展开为自包含形式：补上显式 `version`，`[lints]` 继承移除（上游的 lint
配置不适用于本仓库），依赖写死版本号。源码逻辑未改动。

## 与上游的差异约定

- 上游其他 crate（winc-app、winc-editor 等）未引入；antheia 的应用层与
  编辑逻辑是本仓库自有实现。

## cpui

`cpui/` 下的 cpui、cpui-render、cpui-icons 来自 [cpui](https://github.com/DEEIX-AI/cpui)（DEEIX-AI），
**Apache-2.0 License**，见 [`cpui/LICENSE`](./cpui/LICENSE) 与 [`cpui/NOTICE`](./cpui/NOTICE)。

- 固定版本：标签 v0.2.1，commit `bab84558a3617730f8036fd4b8617208ca284784`
- 用途：窗口、输入法、无障碍、文字光栅化与 CPU 绘制；界面控件按本项目的设计令牌自绘。
- 本地补丁见 [`cpui/PATCH.md`](./cpui/PATCH.md)，都标了 `antheia patch`。

说明：Winc 仓库现已改用 GPL-3.0；本目录的 winc-* 取自其 Apache-2.0 时期的提交，之后不再从 Winc 拷贝新代码。这三个 crate 会逐步换成本仓库自己的实现。
