# 发行方案：单文件 exe + Inno Setup 安装包（2026-10-31 定稿）

## 一、主线：Windows 单文件 exe

**跨平台搁置**（用户定调）。理由是现实而非偷懒：项目与 Windows 深度耦合的
部分不止一处 —— DirectWrite 字体探测、IME 组字路径、CF_HTML 富文本粘贴、
`ShellExecuteW` 链接打开、文件监视后端。每一样在 macOS/Linux 都要找等价物
并重新测，是数月级工程；而当前用户全在 Windows 上。等 Windows 主线稳定后
再评估。

## 二、安装形态

| 形态 | 定位 |
|---|---|
| **单文件 exe** | 主交付物：GitHub Releases 直接下载，解压即用（绿色版） |
| **Inno Setup 安装包** | 支线：给「想双击安装」的用户，顺带解决文件关联与开始菜单 |

两者**共用同一个 exe**，安装目录与绿色版解压路径一致
（`%LOCALAPPDATA%\Programs\Antheia-MD`），互相升级无缝。

脚本：`scripts/installer/antheia.iss`（Inno Setup 6）。

### 关键设计

1. **按用户安装**（`PrivilegesRequired=lowest`）：不要管理员，写到
   `%LOCALAPPDATA%`，与现有绿色版布局一致。
2. **文件关联不碰 UserChoice 哈希**：写 ProgID（`Antheia.MD`）+
   `OpenWithProgids`，用户在资源管理器「打开方式 → 始终使用」里选一次
   即成默认。Windows 对 UserChoice 有哈希保护，程序代写会被拒绝并回弹。
3. **双图标**：
   - 应用图标：正式 logo（深色 a + 白花 + 绿叶），源图
     `assets/antheia-logo.webp`。`scripts/installer/gen-app-icon.py`
     逐尺寸生成 16/24/32/48/64/128/256 七档，同时写入
     `assets/antheia-app.ico`（安装包 / 快捷方式）与
     `crates/antheia-app/windows/antheia-icon.ico`（exe 内嵌资源）。
     32 以下会收紧留白并轻微锐化，避免弧边糊成一团。
   - 文档图标：`assets/markdown-doc.ico`（ProgID 的 DefaultIcon 指向它），
     `scripts/installer/gen-doc-icon.py` 生成。64 以上是白纸折角 +
     Markdown 标记；**48 以下换成深蓝圆角块 + 白色粗 M↓，16/24 只留
     粗 M** —— 细线纸页在缩略图里糊成一团灰，小尺寸要的是色块和轮廓，
     所以不缩放大图、单独重画。
   - Markdown 标记是自由授权的 dcurtis/markdown-mark 几何重画，
     不直接使用 Typora 的商用图标文件。
   - ⚠️ **换图标的完整链路**：跑 `gen-app-icon.py` / `gen-doc-icon.py`
     → 在 `crates/antheia-app/windows/` 下执行 `llvm-rc antheia.rc`
     重新生成 `antheia.res` → `cargo build --release`。
     exe 内嵌的是预生成的 `.res`，不是 ico；跳过中间那步，
     ico 换了、exe 也重建了，图标却仍是旧的（2026-11-06 踩过）。
4. **卸载保留用户数据**：settings.json、恢复快照、最近列表都在
   `%APPDATA%\Antheia-MD`，卸载不删。

## 三、体积

实测（2026-10-31）：

| 项 | 大小 |
|---|---:|
| release exe（strip + lto thin 已开） | 50.1 MB |
| LZMA2 极限压缩后（Inno 同类压缩） | **≈ 12.8 MB** |

exe 本体大的主因：ratex 内嵌公式字形轮廓（数学渲染不依赖系统字体，
是功能而非赘肉）。安装包 13MB 在同类里完全正常（Typora 安装包 ~90MB）。

### 2026-11-02 再瘦一轮

`image` 关掉 default features（avif→rav1e 是白扛的 AV1 **编码器**，
本应用只编码 PNG；exr/hdr/tiff 等同理）+ `lto = "fat"` + 去掉未用的
pulldown-cmark html feature：

| 项 | 大小 |
|---|---:|
| release exe（本轮之后） | **41.3 MB**（原 50.1） |
| 7z 极限压缩包（`dist/antheia-md.exe.7z`） | **10.2 MB** |
| UPX `--lzma -9` 单文件 | **11.6 MB**，启动实测正常；但加壳 exe 有 AV 误报风险，对外分发用 7z 更稳 |

两种压缩形态**功能无损**：解码格式裁剪只影响 avif/tiff/exr 等浏览器
剪贴板里不会出现的格式（运行时报 Unsupported，不再静默白编）。
`panic = "abort"` 仍不做：`inline_math` / `media.rs` 的 `catch_unwind`
是「渲染崩溃回退文本」的兜底，abort 会把兜底变成整个进程崩掉。

后续如需再瘦：`panic = "abort"`（约省 1-2MB，代价同上，不做）；
图片解码依赖现已是真正的最小集。

## 四、自动更新（GitHub Releases）

### v1：检查 + 引导（下一步待实现）

- 应用内嵌版本号（`env!("CARGO_PKG_VERSION")`）
- 启动 30 秒后后台 GET
  `https://api.github.com/repos/<owner>/<repo>/releases/latest`
  （zed-reqwest 已在依赖树，纯文本 JSON）
- 比对 `tag_name` 与当前版本 → 新版本弹一条 toast：
  「发现新版本 x.y.z → 前往下载」点击 `ShellExecuteW` 打开 release 页
- 设置里留「自动检查更新」开关（默认开）+「检查更新」命令
- **优点**：零风险（不做文件替换）、零维护（GitHub 托管一切）、
  失败静默（离线/限流不烦人）

### v2：应用内自更新（可选，等 v1 稳定后评估）

1. 下载 `antheia-md.exe` 到 `%TEMP%` + 下载 release 附带的
   `SHA256SUMS` 校验
2. 校验通过 → **重命名正在运行的 exe** 为 `antheia-md.exe.bak`
   （Windows 允许重命名运行中的可执行文件，这是单文件自更新的关键技巧）
3. 新 exe 移到原位 → toast「重启完成更新」
4. 下次启动成功后删除 `.bak`

不引入第三方更新框架（electron-updater 类）：单文件场景自更新总共
百来行，框架的维护成本大于收益。无代码签名时 SmartScreen 会拦
**首次运行**——个人项目先接受，README 写清「更多信息 → 仍要运行」。

## 五、发布流程（每次发版）

发版前门禁（2026-11-04 起，缺一项不打 tag）：

- `cargo test --workspace` 全绿、`scripts/check-boundaries.sh` 通过
- release 构建产物跑过 `native-smoke.ps1`（含 `-Blocks`）
- 编码 / 行尾往返：CRLF、LF、UTF-16、GB18030 文件「打开 → 编辑 → 保存」
  后字节格式不变（2026-11-04 的 CRLF 收口即由此门禁驱动）
- README「已知限制」与 BACKLOG 状态已同步

1. `Cargo.toml` 升版本号（AppId/AppVersion 在 .iss 里同步）
2. `cargo build --release`
3. 上传 `antheia-md.exe`（绿色版）+ 运行 Inno Setup 产出
   `Antheia-MD-setup-x.y.z.exe`（安装版）
4. 附 `SHA256SUMS` 文本（v2 起用于校验）
5. tag = 版本号，GitHub Release 描述写变更摘要
