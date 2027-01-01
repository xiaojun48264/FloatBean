# 浮豆 FloatBean

一款以桌面灵动岛为入口的 Windows 效率工具箱：抬眼看性能状态，框选即离线 OCR 与翻译。

## 核心文档

- [产品设计与验收规范](docs/FloatBean.md)（含 26 项验收用例 `I01`–`Q01`）
- [系统架构设计](docs/architecture/FloatBean-Architecture.md)（进程边界、Crate 依赖与状态机）
- [截图与翻译 UI 规范](docs/architecture/Screenshot-Translation-UI.md)
- [26 项产品验收矩阵](docs/development/regression-matrix.csv)
- [品牌资产](assets/brand/)：[界面标志](assets/brand/FloatBean.svg)、[横版标志](assets/brand/FloatBean-lockup-light.svg)、[Windows ICO](assets/brand/FloatBean-app.ico)、[macOS ICNS](assets/brand/FloatBean.icns) · [规格与选用说明](docs/FloatBean.md#12-正式-logo-与视觉规则)

## 目录结构

```text
FloatBean/
├── .github/workflows/   # CI 质量门禁（quality.yml）与软件发布（release.yml）
├── assets/brand/        # 应用图标与界面内嵌品牌素材
├── crates/
│   ├── floatbean/       # 桌面应用入口、运行时协调、编辑器桥接与性能监控
│   ├── fb-core/         # 领域模型、契约、状态机、设置、安装校验
│   ├── fb-ui/           # 基于 Rune 的灵动岛、截图编辑器、译文卡、贴图与设置界面
│   ├── fb-win/          # Windows 原生适配（DXGI 抓帧、WinRT OCR、UIA 划词、热键、计数器、剪贴板）
│   ├── fb-image/        # 截屏会话、标注/遮挡合成与 PNG 导出协议
│   ├── fb-language/     # 独立离线语言子进程（Windows OCR + Hy-MT3 1.8B INT4）
│   ├── fb-metrics/      # 系统指标采集窗口、趋势与冻结状态
│   └── fb-wire/         # 零依赖二进制管道协议
├── engines/hy-mt3/      # Hy-MT3 模型清单、许可与第三方声明
└── docs/                # 产品规范、架构设计、验收矩阵与验收证据记录
```

## 构建与运行

工作区固定 Rust `1.99.1`（Edition 2024，resolver 3，`x86_64-pc-windows-msvc`）与 Rune 提交 `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`。

```bash
# 获取锁定依赖并构建整个工作区（确保 floatbean.exe、fb-language.exe、fb_win.dll 来自同一次构建）
cargo fetch --locked
cargo build --workspace --locked

# 启动桌面客户端
./target/debug/floatbean.exe
```

首次启动在主屏顶部显示 CPU / GPU 灵动岛胶囊，悬停 100 ms、长按 400 ms 或按 `Alt+Shift+I` 打开性能总览；设置保存在 `%LOCALAPPDATA%\FloatBean\settings.json`。OCR 使用 Windows 内置识别能力，离线翻译按同目录下 `language/hy-mt3/` 固定清单就绪状态自动启用；缺少语言能力时仍可正常截图、标注与手动输入。

## 质量检查与发布 CI

```bash
# 本地格式、静态检查、全量测试与发布构建
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
```

- **质量门禁**（[quality.yml](.github/workflows/quality.yml)）：在每次 push / PR 自动执行工具链校验、`fmt`、`check`、`clippy -D warnings`、`cargo test`、`cargo build` 与 Crate 依赖边界检查。
- **软件发布**（[release.yml](.github/workflows/release.yml)）：推送语义化版本标签 `vX.Y.Z`（或手动 `workflow_dispatch`）触发，校验版本号与 `Cargo.toml` 一致，运行全量检查与 Release 构建，支持通过 `WINDOWS_SIGN_PFX_BASE64` / `WINDOWS_SIGN_PASSWORD` Secret 可选 Authenticode 签名，最终打包 `floatbean-<version>-windows-x64.zip`、`manifest.json` 与 `SHA256SUMS.txt` 并发布至 GitHub Release。
