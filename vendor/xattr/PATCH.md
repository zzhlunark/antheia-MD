# xattr 0.2.3 本地补丁

## 为什么需要

`gpui` 0.2.2 的传递依赖链：

```
gpui → gpui_http_client → zed-async-tar 0.5.0-zed → xattr ^0.2.3
```

`xattr` 0.2.3 是 0.2 系列的最后一个版本（0.2.3 之后直接跳到 1.0），
所以 `^0.2.3` 无法升级；上游也不会为这种小事发新版。

而 `xattr` 的 `src/sys/mod.rs` 里对 `android/linux/macos` 这一组平台
写死了：

```rust
pub const ENOATTR: ::libc::c_int = ::libc::ENOATTR;
```

`libc` 在 **0.2.183 起移除了 Linux 下的 `ENOATTR`**（该常量是 BSD 语义，
Linux 上对应的是 `ENODATA`）。于是 `xattr 0.2.3` + 新 `libc` 在 Linux 上
编译失败：

```
error[E0425]: cannot find value `ENOATTR` in crate `::libc`
  --> xattr-0.2.3/src/sys/mod.rs:12:56
```

## 改了什么

按 `target_os` 分别取常量：Linux 用 `ENODATA`，其余平台保持 `libc::ENOATTR`。
语义完全等价 —— 这正是 libc 自己给这两个平台定的别名关系。

只影响 Linux 编译，且只影响 `ENOATTR` 这一个常量的取值来源。
Windows 构建根本不编译这个模块，所以 Windows 产物不受任何影响。

## 什么时候可以删掉

一旦 `xattr` 发布 0.2.4（或 `gpui` 不再传递引入 `zed-async-tar`），
就可以删掉 `vendor/xattr` 与根 `Cargo.toml` 里的 `[patch.crates-io]`。

## 参考

- libc 移除 Linux `ENOATTR` 的版本区间：0.2.180 有、0.2.190 没有
- 试过「降级 libc」的路：会牵连 `mio`（1.2.4 要 libc ^0.2.183，
  1.1.0 要 ^0.2.159），再牵连要求 `mio ^1.2.0` 的其它传递依赖 ——
  递归下去要降一串包，比打一个补丁脆弱得多。
