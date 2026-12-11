; Antheia-MD 安装包脚本（Inno Setup 6）
; ─────────────────────────────────────────────────────────────
; 设计要点（见 docs/RELEASE.md）：
; 1. 单文件 exe 主线 —— 安装 = 复制一个 exe + 两个图标，没有运行时依赖
; 2. 按用户装（privilegesrequired=lowest）→ %LOCALAPPDATA%\Programs\Antheia-MD
;    与绿色版解压路径一致，老用户升级不换位置
; 3. 文件关联走 ProgID + OpenWithProgids，**不碰 UserChoice 哈希**
;    （Windows 对默认应用的保护，改了会被系统拒绝并回弹）
; 4. 应用图标（exe 内嵌）与 .md 文档图标（单独 ico）是两个文件 ——
;    与 Typora 同款设计
; 5. 压缩：lzma2/max 固实压缩，50MB exe ≈ 13MB 安装包（实测近似值）

#define MyAppName "Antheia-MD"
; 与 Cargo.toml 的 workspace.version 同步（见 docs/RELEASE.md）
#define MyAppVersion "0.2.1"
#define MyAppPublisher "zzhlunark"
#define MyAppExeName "antheia-md.exe"
#define MyAppProgId "Antheia.MD"

[Setup]
AppId={{0B7F1D2A-6A6C-4E23-BD52-C401B67E8A31}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\Antheia-MD
DefaultGroupName={#MyAppName}
; 按用户装：不需要管理员，与 %LOCALAPPDATA% 布局一致
PrivilegesRequired=lowest
; 关联变更在安装/卸载时生效
ChangesAssociations=yes
SetupIconFile=assets\antheia-app.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
OutputDir=output
OutputBaseFilename=Antheia-MD-setup-{#MyAppVersion}
; LZMA2 最大压缩 + 固实：50MB exe → ~13MB
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; 卸载时保留用户数据（settings.json / 恢复快照在 %APPDATA%\Antheia-MD）
UninstallFilesDir={app}

[Files]
Source: "..\..\target\release\antheia-md.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\markdown-doc.ico"; DestDir: "{app}"; Flags: ignoreversion
; 许可与第三方声明放在 exe 旁边，「关于」页的「第三方声明」打开它
Source: "..\..\THIRD-PARTY-NOTICES.html"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："
Name: "associate"; Description: "将 .md 文件关联到 Antheia-MD（推荐）"; GroupDescription: "附加任务："; Flags: checkedonce

[Registry]
; ── ProgID：本应用的文档类型 ──
; 图标用**单独的 markdown-doc.ico**（不是 exe 的图标）——
; 应用一个图标、文档另一个，与 Typora 同款。
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}"; ValueType: string; ValueName: ""; ValueData: "Antheia-MD Markdown 文档"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\markdown-doc.ico,0"
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

; ── 把 ProgID 挂到 .md 扩展名的「打开方式」候选里 ──
; 不写 UserChoice（系统哈希保护，改了会被拒绝）；用户在资源管理器
; 「打开方式 → 始终使用」里选一次即成为默认。
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "{#MyAppProgId}"; ValueData: ""; Flags: uninsdeletevalue
; 友好提示名（资源管理器类型列显示）
Root: HKCU; Subkey: "Software\Classes\.md"; ValueType: string; ValueName: ""; ValueData: "{#MyAppProgId}"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; 无 —— 用户数据（%APPDATA%\Antheia-MD）保留，不静默删
