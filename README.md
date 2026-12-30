# 浮豆 FloatBean

一款以桌面灵动岛为入口的 Windows 效率工具箱：抬眼看性能状态，框选即离线 OCR 与翻译。

## 核心文档

- [产品设计与验收规范](docs/FloatBean.md)（含 26 项验收用例 `I01`–`Q01`）
- [系统架构设计](docs/architecture/FloatBean-Architecture.md)（进程边界、Crate 依赖与状态机）
- [截图与翻译 UI 规范](docs/architecture/Screenshot-Translation-UI.md)
- [26 项产品验收矩阵](docs/development/regression-matrix.csv)
- 品牌资产：[FloatBean.svg](assets/brand/FloatBean.svg)、[FloatBean.png](assets/brand/FloatBean.png)、[FloatBean-app.ico](assets/brand/FloatBean-app.ico)

## 目录结构

```text
FloatBean/
├── .github/workflows/   # CI 质量门禁、构建耗时门禁与发布证据汇总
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
├── scripts/
│   ├── build/           # 受影响包分析、Hy-MT3 离线资源准备
│   ├── test/            # 架构边界、构建门禁、离线包、运行时、证据汇总与桌面探针测试
│   ├── release/         # Windows 离线包打包、校验、安装/回滚与发布证据汇总
│   └── benchmark/       # 构建耗时测量/对比、运行时/语言/采样器性能基准与基线数据
└── docs/                # 产品规范、架构设计、验收矩阵与 T18–T23 验收证据
```

## 构建与运行

工作区固定 Rust `1.99.1`（Edition 2024，resolver 3，`x86_64-pc-windows-msvc`）与 Rune 提交 `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`。

```powershell
# 获取锁定依赖并构建整个工作区（确保 floatbean.exe、fb-language.exe、fb_win.dll 来自同一次构建）
cargo fetch --locked
cargo build --workspace --locked

# 准备本地 Hy-MT3 离线模型与 ONNX Runtime 资源（缓存就绪后可加 -Offline）
pwsh -NoProfile -File ./scripts/build/Prepare-HyMt3.ps1 -Profile debug

# 启动桌面客户端
./target/debug/floatbean.exe
```

首次启动在主屏顶部显示 CPU / GPU 灵动岛胶囊，悬停 300 ms、长按 400 ms 或按 `Alt+Shift+I` 打开性能总览；设置保存在 `%LOCALAPPDATA%\FloatBean\settings.json`。OCR 使用 Windows 内置识别能力，离线翻译按本地 Hy-MT3 资源就绪状态自动启用；缺少语言能力时仍可正常截图、标注与手动输入。

## 测试与质量门禁

```powershell
# 格式、静态检查与全量工作区单元测试
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Crate 依赖边界与受影响包分析
pwsh -NoProfile -File ./scripts/test/Test-Architecture.ps1 -Scope Core -Offline
pwsh -NoProfile -File ./scripts/test/Test-AffectedPackages.ps1

# 构建耗时门禁、离线包与发布证据契约测试
pwsh -NoProfile -File ./scripts/test/Test-BuildGate.ps1
pwsh -NoProfile -File ./scripts/test/Test-MeasureBuild.ps1
pwsh -NoProfile -File ./scripts/test/Test-OfflineBundle.ps1
pwsh -NoProfile -File ./scripts/test/Test-RuntimeHarness.ps1
pwsh -NoProfile -File ./scripts/test/Test-ReleaseEvidence.ps1

# Windows 灵动岛原生窗口探针 / 交互验证宿主（发送输入需显式传 -RunInteractive）
pwsh -NoProfile -File ./scripts/test/Test-IslandDesktop.ps1 -Mode Window -Offline
pwsh -NoProfile -File ./scripts/test/Test-IslandDesktop.ps1 -Mode Live -Offline
```

## 打包、基准与发布证据

```powershell
# 打包并校验 Windows 离线安装包
pwsh -NoProfile -File ./scripts/release/New-WindowsBundle.ps1 -Profile release -OutputDirectory ./artifacts/bundle
pwsh -NoProfile -File ./scripts/release/Verify-OfflineBundle.ps1 -BundleDirectory ./artifacts/bundle -TrustedSignature FloatBean

# 构建耗时采集与双阈值对比（超过 20% 且超过 100 ms 连续两轮阻断）
pwsh -NoProfile -File ./scripts/benchmark/Measure-Build.ps1 -Scope Full -Rounds 5 -Workers 1 -OutputDirectory ./artifacts/build-sample
pwsh -NoProfile -File ./scripts/benchmark/Compare-Build.ps1 -Baseline ./scripts/benchmark/baselines/production-baseline.csv -Sample ./artifacts/build-sample/samples.csv -ReportPath ./artifacts/build-gate.json

# 汇总 T18–T23 验收证据（阻断时默认返回非零，CI 非发布分支使用 -AllowBlocked）
pwsh -NoProfile -File ./scripts/release/Collect-ReleaseEvidence.ps1 -OutputPath ./artifacts/release-evidence.json -AllowBlocked
```

### 发布 CI（GitHub Actions）

[release.yml](.github/workflows/release.yml) 支持通过推送语义化版本标签（`vX.Y.Z` 或 `vX.Y.Z-rc.1`）自动触发，或在 GitHub Actions 页面手动 `workflow_dispatch` 试跑或发布：

- **构建与门禁**：固定 Rust `1.99.1-x86_64-pc-windows-msvc`，依次校验标签与 `Cargo.toml` 版本一致、运行 `fmt` / `clippy -D warnings` / `cargo test` / 架构边界与离线包契约测试，随后执行 Release 构建并打包校验。
- **可选代码签名**：若仓库配置了 `WINDOWS_SIGN_PFX_BASE64` 与 `WINDOWS_SIGN_PASSWORD` Secret（以及可选变量 `WINDOWS_SIGN_TIMESTAMP_URL`），会在生成清单前自动对可执行文件、DLL 与安装脚本进行 Authenticode 签名。
- **发布产物**：自动生成并校验 `floatbean-<version>-windows-x64.zip`、`manifest.json`、`bundle-verification.json`、`SHA256SUMS.txt`、`release-evidence.json` 及安装/校验脚本并上传至 GitHub Release。
