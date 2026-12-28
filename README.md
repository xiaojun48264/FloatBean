# 浮豆 FloatBean

一款以桌面灵动岛为入口的效率工具箱。抬眼看状态，框选即翻译。

## 阅读与评审

| 需要解决的问题 | 从这里开始 |
| --- | --- |
| 软件如何划分进程、组件与依赖 | [架构交互版](docs/architecture/FloatBean-Architecture.html) 第 01 至 05 章。选择工作区成员可查看变更影响。 |
| 界面、动效和设备读数如何实现 | [架构设计正文](docs/architecture/FloatBean-Architecture.md) 第 06 至 17 章。交互版第 06 章可按帧号对照原片。 |
| 如何加快日常编译、控制回归 | [编译实测与回归方案](docs/architecture/FloatBean-Architecture.html#s18) 第 18 至 23 章、[验证工程与复测指南](docs/architecture/verification/README.md)。 |
| 如何开展产品验收 | [26 项验收矩阵](docs/architecture/verification/regression-matrix.csv)可在表格软件中填写。原始用例在[产品设计文档](docs/FloatBean.md)第 18、19 章。 |
| 如何打印或批注 | [架构评审稿 27 页](output/pdf/FloatBean-Architecture.pdf) · [产品设计稿 22 页](output/pdf/FloatBean.pdf) |

请将交付包完整解压，使用本地浏览器打开 HTML。正文、图表与动效支持离线阅读。附件使用相对路径，外部技术参考需联网。运行验证项目首次需要获取锁定依赖。

## 基线与实施范围

[产品交互版](docs/FloatBean.html)收录原始设计与动效。已有视觉以[定位简报](docs/reference/浮豆FloatBean-产品定位.pdf)、[动效原片](docs/reference/浮豆FloatBean-灵动岛动效.mp4)和独立 [SVG](assets/brand/FloatBean.svg)、[PNG](assets/brand/FloatBean.png) 与桌面白底 [ICO](assets/brand/FloatBean-white.ico) 为准。

架构评审稿 v1.0 采用 Rust 和 [Rune](https://github.com/anomalyco/rune/tree/fe9b5cfd5409a32d66958d3ecad4645197ae2c75)，首轮目标暂定 Windows 11 x64。[实测记录](docs/architecture/verification/results/tests.txt)和[计时汇总](docs/architecture/verification/results/summary.csv)只覆盖独立验证工程。桌面客户端已接入生产工作区，安装包和完整实机验收仍待完成。

## 生产工作区与回归入口

生产 Cargo 工作区位于仓库根目录，包含 `floatbean` 桌面入口、`fb-language` 语言进程和六个边界库。工作区固定 Rust 2024、resolver 3、Rune 提交 `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`，提交 `Cargo.lock` 后使用 `--locked` 检查。

Windows 桌面入口使用 Rune 事件循环。运行前用 `cargo build --workspace --locked` 构建整个工作区，确保 `target/debug/` 中的 `floatbean.exe`、`fb-language.exe` 和 `fb_win.dll` 来自同一次构建。启动 `floatbean.exe` 后，在截图编辑器中选择「提取文字」可按需启动语言进程。OCR 需要 Windows 已安装的简体中文或英文识别能力。缺少识别能力时可手动输入，普通截图仍可使用。

首次启动在主屏顶部显示 CPU、GPU 胶囊。默认悬停 300 毫秒、长按 400 毫秒或按 `Alt+Shift+I` 打开性能总览。点齿轮可预览并调整常驻项、动效、多屏位置与快捷键。设置保存在 `%LOCALAPPDATA%\FloatBean\settings.json`。手动隐藏后从托盘「切换灵动岛」恢复。见[灵动岛 I01–I07 验收记录、界面和原生窗口日志](docs/reports/FloatBean-Island-I01-I07.md)。

独立语言进程已接入中英双向 OPUS-MT INT8。两个方向都未通过固定语料门槛，桌面隐藏翻译入口，仍可离线提取和复制原文。见[离线翻译实测与复测步骤](docs/reports/FloatBean-Offline-Translation.md)和[截图、监控与语言服务修复记录](docs/reports/FloatBean-Editor-Monitor-Language.md)。

在 Windows x64 仓库根目录执行以下命令准备开发验证环境。首次准备会下载锁定版本的资源。缓存就绪后可给准备脚本加 `-Offline`，应用运行及评测均使用本地资源。

```powershell
pwsh -NoProfile -File scripts/Prepare-Marian.ps1
$out = "artifacts/opus-$([guid]::NewGuid())"
& ./target/debug/fb-language.exe --evaluate $out
pwsh -NoProfile -File scripts/Test-MarianEvaluation.ps1 -Results $out
```

```powershell
# 依赖方向与锁文件检查
pwsh -NoProfile -File ./Test-Architecture.ps1 -Scope Core -Offline

# R0 规则层。包含生产纯逻辑测试和验证工程 17 项规则
pwsh -NoProfile -File ./Test-R0.ps1 -Offline

# R1 Rune 层。包含生产 UI、两个入口链接和验证工程 Rune 样本
pwsh -NoProfile -File ./Test-R1.ps1 -Offline

# Windows 主屏短暂显示悬浮岛，检查窗口样式与两种动效
pwsh -NoProfile -File ./scripts/Test-IslandWindow.ps1 -Offline

# 只构建隔离的 Windows 交互验证宿主。发送输入须显式加 -RunInteractive，见 I01–I07 记录
pwsh -NoProfile -File ./scripts/Test-IslandLive.ps1 -Offline

# Q6 构建样本与双阈值自检
pwsh -NoProfile -File ./Test-BuildGate.ps1
```

`Measure-Build.ps1` 会把冷构建、热构建、改动重编和工具链元数据写入独立目录。`Compare-Build.ps1` 先在首轮同时超过 20% 和 100 ms 时发出复测警告，只有连续两轮都超过双阈值并使用 `-FailOnSlowdown` 才返回非零状态。失败时仍保留 JSON 报告。

离线安装包合同由 `scripts/New-OfflineBundle.ps1` 和 `scripts/Verify-OfflineBundle.ps1` 提供。它们复制资源、写入版本/协议/大小/SHA-256 清单并拒绝缺失、篡改、重复或额外文件。`signature` 字段是待注入的签名声明，验证结果保持 `signature_status=declared-signature-unverified`，因为本仓库没有证书签名会话。真实 Windows 安装器签名仍需单独提供。

运行时性能使用 `scripts/Measure-RuntimePerformance.ps1`，输出启动 P95、失败数、私有工作集、工作集和句柄峰值以及原始样本。`scripts/Run-StabilityLoop.ps1` 支持指定迭代，省略时运行默认 8 小时循环。两者只保留运行主机的观测，不能把本地样本当作发布机实测。`scripts/Collect-ReleaseEvidence.ps1` 将 T18 至 T23 Markdown 表格汇总为机器可读 JSON，遇到阻断时默认返回非零码，`-AllowBlocked` 只用于保留待补证据的 CI 报告。

构建样本使用同一份锁文件和工具链元数据，并记录受影响包、编译、链接、排队、测试和缓存恢复阶段。`Get-AffectedPackages.ps1` 可按变更路径计算反向依赖闭包。`Test-Architecture.ps1` 支持 `Core`、`UI`、`Windows`、`Language` 和 `Full` 范围。未显式传入 `-Workers` 时按构建机处理器数量选择并行度，样本元数据会固定实际值。

```powershell
# 只测受影响包。冷构建仅用于描述，不参与回退阻断
pwsh -NoProfile -File ./Measure-Build.ps1 -Scope UI -ChangedPath crates/fb-ui/src/lib.rs -Rounds 5

# CI 中保留双阈值判定和 JSON 报告
pwsh -NoProfile -File ./Compare-Build.ps1 -Baseline ./baseline/samples.csv -Sample ./artifacts/samples.csv -Recheck ./artifacts/recheck.csv -FailOnSlowdown -ReportPath ./artifacts/build-gate.json
```
