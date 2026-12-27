# 浮豆 FloatBean 架构验证与复测指南

[架构正文](../FloatBean-Architecture.md) · [交互版](../FloatBean-Architecture.html) · [产品验收原文](../../FloatBean.md) · [回归矩阵](regression-matrix.csv)

本目录是独立 Cargo 工作区。原型只用于验证依赖方向、编译与链接成本、状态规则和 Rune 内存交互。代码不进入桌面事件循环。运行测试无需截图、真实模型、管理员权限或系统热键注册。本目录中的 `Measure-Build.ps1`、`Compare-Build.ps1` 和 `Test-BuildComparison.ps1` 只服务于这个独立工作区及其历史记录。当前生产工程的格式 2 测量与 Q6 门禁统一使用项目根目录的 `scripts/` 脚本。

**本轮结果**　17 项核心测试与 3 项 Rune 测试通过。6 组构建实验记录 247 次 Cargo 调用，包括 1 次发布构建。客户端真机验收、模型效果、常驻开销和 8 小时稳定性仍待实现后验证。

## 1　按改动选择检查

| 要验证的内容 | 执行方式 | 覆盖边界 |
| --- | --- | --- |
| 改计时、采样、协议或票据 | `-Scope Core` | 查依赖图，运行 17 项规则测试并核对必测名称。没有 Rune 编译。 |
| 改 UI、锁文件或计划合并 | `-Scope Full` | 额外检查全工作区所有目标，实际链接样本，并运行 3 项 Rune 测试。 |
| 改 Windows DXGI 取景或 `fb-win` → `fb-image` 依赖 | `-Scope Full -Offline` 与下方最小测试 | 检查直接依赖白名单、`windows` 的 `cfg(windows)` 隔离，并验证 `WindowsCapture` 与 `FrameSource` 公共接口。 |
| 检查生产耗时判定逻辑 | `scripts/Test-BuildGate.ps1` | 覆盖格式 2、受影响包、Language 场景、阶段原因和 Q6 双阈值。无需 Rust 工具链。 |
| 复查生产编译耗时 | `scripts/Measure-Build.ps1` 和 `scripts/Compare-Build.ps1` | 生成并比较格式 2 记录，含冷构建、无改动重跑、改规则、改 UI、Language 和受影响包。使用离线锁定依赖。 |
| 复现独立验证工作区 | 本目录内的 `Test-Architecture.ps1` 与 `Test-BuildComparison.ps1` | 仅覆盖本目录的历史原型与随附格式 1 记录，不作为生产门禁。 |
| 记录正式产品验收 | [regression-matrix.csv](regression-matrix.csv) | I01 至 Q01 共 26 条，含输入、通过证据、现有测试范围及待填栏。 |

在 PowerShell 7.2 或以上版本中从项目根目录运行生产脚本。复现本轮数据采用 Rust 与 Cargo 1.99.1、Windows 11 x64、MSVC 构建工具和 Windows SDK。先确保 `rustc -Vv` 的目标为 `x86_64-pc-windows-msvc`。

```powershell
# 当前生产工程的规则检查与格式 2 Q6 门禁
Set-Location -LiteralPath .

pwsh -NoProfile -File ./scripts/Test-Architecture.ps1 -Scope Core
pwsh -NoProfile -File ./scripts/Test-Architecture.ps1 -Scope Full -Workers 3
pwsh -NoProfile -File ./scripts/Test-BuildGate.ps1

# 仅首次或本地依赖缓存缺失时联网获取
cargo fetch --locked

# 仅在需要复现独立验证工作区时运行这些脚本
Set-Location -LiteralPath ./docs/architecture/verification
pwsh -NoProfile -File ./Test-Architecture.ps1 -Scope Core
pwsh -NoProfile -File ./Test-Architecture.ps1 -Scope Full -Workers 3
pwsh -NoProfile -File ./Test-BuildComparison.ps1
```

### DXGI 取景依赖的最小检查

该改动的测试 seam 是 `fb-win::WindowsCapture` 的能力与错误分类，以及 `fb-image::FrameSource` / `CaptureCoordinator` 的公共帧边界。测试不访问私有实现。先运行架构门禁，再运行两个包的取景测试。非 Windows 主机应确认能力明确为不可用，不能伪造帧。Windows 主机的驱动或权限失败应保持分类错误。

```powershell
pwsh -NoProfile -File ./scripts/Test-Architecture.ps1 -Scope Full -Offline
cargo test --locked --offline -p fb-win --test capture
cargo test --locked --offline -p fb-image --test capture
```

CI 应单独执行各条命令，任一命令退出码非零即结束当前检查。锁定的 [Rune UI 提交](https://github.com/anomalyco/rune/tree/fe9b5cfd5409a32d66958d3ecad4645197ae2c75)与 [Cargo.lock](Cargo.lock) 一起使用。核心包没有第三方依赖，但工作区的元数据检查仍需要本机有完整依赖源码。已缓存后所有验证脚本都通过 `--offline --locked` 调用 Cargo。

## 2　哪些行为有实证

| 文件 | 实际检查 |
| --- | --- |
| [core/src/lib.rs](core/src/lib.rs) | 悬停、移出、Esc、隐藏原因、设备代次、60 秒开闭区间、速率、最忙引擎、授权、票据、排队、隐藏回执、请求头长度、实色替换。 |
| [ui/src/lib.rs](ui/src/lib.rs) | Rune 虚拟帧下，150% 缩放的命中宽度由 48 变为 120。区分 299 和 300 ms。解析四组默认快捷键。 |
| [ui/src/main.rs](ui/src/main.rs) | `fb-link-check` 把外壳构造链交给链接器。脚本只编译，不启动该程序。 |
| [required-tests.txt](required-tests.txt) | 核对每个必测名称都得到 `ok`。删掉、忽略、过滤或改名会使对应检查失败。新增或删除基准项要与源码一起评审。 |
| [results/tests.txt](results/tests.txt) | 保留本次完整检查、各用例与测试统计。 |
| [results/comparison-tests.txt](results/comparison-tests.txt) | 保留 16 组异常输入的判定结果。 |

工作区默认成员只有 `fb-core-check`。单独运行 `cargo test` 会漏掉 UI 包。手动排障可用下列命令。它们不校验必测清单，合并时请执行 `-Scope Full`。

```powershell
cargo test --locked --offline -p fb-core-check --lib
cargo test --locked --offline --workspace --lib
cargo check --locked --offline --workspace --all-targets
cargo build --locked --offline -p fb-ui-check --bin fb-link-check
```

`shell_contract`、`tray_contract`、`shortcut_contract` 等函数用于核对 API 签名。托盘持有、真实系统热键冲突、鼠标穿透、焦点、DPI、隐藏后的首帧、GPU 与磁盘计数器仍需独立的 Windows 交互会话。真实语言进程、模型和云服务也未运行。协议测试只覆盖部分入站请求的长度与字段校验。

[回归矩阵](regression-matrix.csv)里 18 项有相关规则或交互样本。即使对应函数全部通过，也不能据此改写“客户端实测状态”。另外 8 项暂无直接对应的自动验证。矩阵采用 UTF-8 BOM 编码，可在表格软件中打开。每次测试先保留本轮副本，将首次失败材料及复测证据分列填写。

## 3　如何复测编译性能

```powershell
# 从项目根目录运行。每次创建独立源码副本与目标目录，先后执行以避免两次测量相互竞争
Set-Location -LiteralPath .
pwsh -NoProfile -File ./scripts/Measure-Build.ps1 -Scope Full -Workers 3 -Rounds 5 -WithRelease -OutputDirectory ./artifacts/build/default-j3
pwsh -NoProfile -File ./scripts/Measure-Build.ps1 -Scope Full -Workers 8 -Rounds 5 -OutputDirectory ./artifacts/build/default-j8
pwsh -NoProfile -File ./scripts/Measure-Build.ps1 -Scope UI -Workers 3 -Rounds 5 -DesktopSubset -OutputDirectory ./artifacts/build/subset-j3
```

每条命令会显示工作副本位置。在临时目录中单独保存 `samples.csv`、`samples.json`、`toolchain.txt`、每次命令的日志和 Cargo 计时报告。每行还记录受影响包以及编译、链接、排队、测试和缓存恢复阶段。可用 `-WorkRoot` 指向有足够空间的本地目录。不会清理当前项目缓存或改写原文件。测量结束后自行保留结果与报告，临时工作副本内的目标目录可按需清理。

| 场景 | 方法 | 比较口径 |
| --- | --- | --- |
| `cold_core_test` | 新目录只编译规则并测试 | 验证核心不需要 Rune |
| `cold_check`、`cold_dev`、`cold_release` | 分别新建目录，检查、开发链接、可选发布链接 | 本地已缓存依赖源码，未清空系统磁盘缓存。冷发布只测一次。 |
| `warm_core_test`、`warm_check`、`warm_dev`、`warm_workspace_test` | 相同目录、相同指令重复执行 | 分别反映规则、检查、开发、全部测试的调度和执行成本 |
| `edit_core_test`、`edit_core_dev` | 在副本里交替使用 `elapsed_ms == 0` 和 `elapsed_ms < 1` | 比较改规则后单测与重建链接样本。两式对无符号整数等价。 |
| `edit_ui_dev` | 交替替换外壳标题，重建链接样本 | 验证 UI 改动的编译影响 |
| `tests_after_dev`、`restore_ui`、`restored_tests` | 开发构建后首次全测、还原 UI 后重建、还原规则后全测 | 确认基准源码恢复成功，不进入七组中位数判定 |

`wall_ms` 从启动 Cargo 前计至命令返回，包括编译、必要的链接或测试执行。`units` 统计日志中以 Compiling 或 Checking 开始的记录，`rune_units` 只统计 Rune 包。两者不等于编译器调用次数。分阶段分析用 `--timings` 生成的报告，重叠运行的单元时间不能直接相加。`phase_reason` 记录每个阶段的数据来源。`link_ms=0` 只有在 `phase_reason` 明确写出 `link=no_link_stage` 时才表示该命令没有链接阶段。计时报告或命令计时缺失时，阶段保持 `invalid:*`，生产门会拒绝该样本。

## 4　判断变慢与排除误判

```powershell
# 用根脚本回放同一功能集和并行度的两轮格式 2 样本
Set-Location -LiteralPath .
pwsh -NoProfile -File ./scripts/Compare-Build.ps1 -Baseline ./artifacts/build/default-j3/samples.csv -Sample ./artifacts/build/repeat-j3/samples.csv
pwsh -NoProfile -File ./scripts/Compare-Build.ps1 -Baseline ./artifacts/build/default-j8/samples.csv -Sample ./artifacts/build/repeat-j8/samples.csv
pwsh -NoProfile -File ./scripts/Compare-Build.ps1 -Baseline ./artifacts/build/subset-j3/samples.csv -Sample ./artifacts/build/subset-repeat-j3/samples.csv
```

实测时将两个路径替换为**同一机器**的旧版和新版 `samples.csv`。各自保留同名 JSON。脚本校验工作区根清单、锁文件、工具链、任务数、功能集、受影响包、缓存键、试次与命令。操作者仍需核对操作系统、硬件、电源策略、构建环境变量、编译缓存和后台负载。换工具链或依赖后单独建基线，跨配置实验只做描述性比较。缺失阶段数据、工具链不一致或缓存污染会使检查失败。

每个热场景至少 5 次。中位数增加超过 100 ms 且增幅超过 20% 时发出复测警告。独立复测同样越线才加 `-FailOnSlowdown` 阻止合并。冷构建不适用这个统计条件。任一试次失败、数据不全、改源码未触发编译、核心或热场景重编 Rune 会使检查失败。首次记录不能被复测覆盖。

## 5　原始记录与复核

本次使用 Windows 11 专业版、i5-13600KF、14 核 20 线程、约 32 GiB 内存。开发和测试配置均为 `debug = 0`、`incremental = true`。实验顺序如下。每份 CSV 旁有一份记录运行配置的同名 JSON。前五组的 JSON 根据实验留存的工具链、原始清单、锁文件及试次补录，最后一组由脚本直接生成。

| 顺序 | 文件 | 任务与配置 | 行数 |
| --- | --- | --- | --- |
| 1 | [default-j3](results/default-j3.csv) | 3，Rune 默认，含一次发布构建 | 42 |
| 2 | [default-j8](results/default-j8.csv) | 8，Rune 默认 | 41 |
| 3 | [subset-j3](results/subset-j3.csv) | 3，裁减功能 | 41 |
| 4 | [repeat-j8](results/repeat-j8.csv) | 8，Rune 默认复测 | 41 |
| 5 | [repeat-j3](results/repeat-j3.csv) | 3，Rune 默认复测 | 41 |
| 6 | [subset-repeat-j3](results/subset-repeat-j3.csv) | 3，裁减功能复测 | 41 |

[汇总表](results/summary.csv)按轮次列出最小值、中位数、最大值与 Rune 记录峰值。[编译单元表](results/units.csv)摘录 13 份 Cargo 计时报告的 699 条单元记录。架构第 19 章对每个并行度合并两轮共 10 个热样本后排序，取第 5 与第 6 个样本的平均值。冷构建直接列出两次观测。

[裁减清单](subset-config/Cargo.toml)供测量脚本复制到独立工作副本使用，不可在该子目录直接构建。保留 `desktop-shell` 和必要的文字、图像、辅助功能开关后，3 个任务的两次开发构建为 89.62 秒、60.20 秒。样本尚不能证明裁减稳定提速，且未核验真实视觉和无障碍能力。

这批数据描述验证工程。正式工程建立后，使用相同计时口径重测桌面进程、语言进程、全套回归、安装和资源打包，单列测试执行、队列等待、缓存恢复与峰值内存。生产基线应建在固定的实际构建机上。
