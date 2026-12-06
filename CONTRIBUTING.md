# 贡献指南

中文 · [English](CONTRIBUTING.en.md)

这份文档写给想为 Antheia-MD 出一份力的人：怎样构建、怎样测试、提交时要注意什么。

无论是报告一个问题、改一个错字，还是实现一项功能，都非常欢迎。

## 报告问题

在 [Issues](https://github.com/zzhlunark/antheia-MD/issues) 里描述你看到了什么、期望看到什么。编辑行为的问题，如果能附上一小段源码，并标出光标在哪、按了哪些键，我们通常很快就能复现。

## 构建

需要 Rust 1.85 或更新的版本（Rust 2024）。在 Windows 上使用 MSVC 工具链：

```powershell
git clone https://github.com/zzhlunark/antheia-MD.git
cd antheia-MD
cargo build -p antheia-app --release
```

产物在 `target/release/antheia-md.exe`。release 构建开了完整的链接期优化，第一次会比较慢。

除了 antheia-app 和 antheia-view，其余 crate 都不依赖窗口，可以在任何平台上编译和测试。在 Linux 或 macOS 上，`bash scripts/check-windows.sh` 会交叉检查 Windows 目标能否编译通过。

## 动手之前

先读一读 [架构](docs/ARCHITECTURE.md)，知道要改的东西在哪一层。改编辑行为，请对照 [编辑行为规范](docs/editing.md)；改界面和动效，请对照 [设计规范](docs/DESIGN.md)。

几条需要遵守的约定：

- **分层自上而下。** 下层 crate 不碰界面库，也不读写文件。`scripts/check-boundaries.sh` 会检查。
- **颜色用设计令牌。** 不要在代码里写死颜色值，从主题里取；动效也一样，从 `antheia_theme::motion` 取。
- **文件不要太长。** 单个源文件一般不超过 500 行，按职责拆成模块。如果拆开反而让一件事散落各处，可以超过，在文件第一行写上 `//! 超过 500 行：原因`。
- **源码只能由用户改。** 编辑器可以帮着补全、续写，但不能悄悄改写用户没碰过的地方，也不能在文件里留下多余的空行。

## 测试

改了哪里，就跑哪里的测试：

```bash
cargo test -p antheia-engine          # 换成你改动的 crate
```

一项工作全部完成、准备提交时，再跑一遍完整检查：

```bash
cargo test -p antheia-text -p antheia-md -p antheia-typeset -p antheia-engine -p antheia-io -p antheia-theme
bash scripts/check-boundaries.sh
bash scripts/check-spec.sh
bash scripts/check-windows.sh
```

修编辑行为的问题时，请先在 `crates/antheia-engine/src/tests/` 里写一条能复现它的测试。测试用 `‸` 表示光标、`«»` 表示选区，例如：

```rust
#[test]
fn enter_continues_list() {
    let mut e = at("- 苹果‸");
    e.enter(false);
    assert_eq!(shown(&e), "- 苹果\n- ‸");
}
```

测试是行为的最终标准。规范和测试对不上时，以测试为准，再回头修正文档。

## 提交

提交信息写成 `范围：摘要`，范围取 crate 的短名（text、md、typeset、engine、view、app、theme、io、media、export），或者 docs、scripts、ci、vendor。例如：

```text
engine：在空列表项上回车时收回列表
```

提交信息和代码注释默认用中文，英文也可以。

较大的改动和每个 PR，请在 [CHANGELOG.md](CHANGELOG.md) 的「未发布」一节里记一行，写用户能感受到的变化。

## 许可

你提交的代码将以 [Apache License 2.0](LICENSE) 发布。
