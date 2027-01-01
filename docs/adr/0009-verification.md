# ADR 0009 用工作区检查、独立评审和实机证据验证变更

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

移除旧构建脚本后，工作流需要独立验证工具链和依赖方向。更新器和擦除功能的评审还发现了单元测试未覆盖的问题。用户取消授权时可能丢失编辑，渲染树也可能延长敏感像素的生命周期。

## 决策

### 用 CI 验证可重复的工程约束

[工具链配置](../../rust-toolchain.toml)固定 Rust `1.99.1` 和 `x86_64-pc-windows-msvc`。[工作区清单](../../Cargo.toml)固定 Edition 2024、resolver 3 和 Rune 提交。日常验证命令见 [AGENTS.md](../../AGENTS.md)。

[质量工作流](../../.github/workflows/quality.yml)先用 `cargo fetch --locked` 取得依赖，再执行格式、离线检查、Clippy、测试和构建。工作流内联解析 `cargo metadata --format-version 1 --locked --offline`，核对成员、Edition 和直接依赖白名单。仓库无需另备 PowerShell 或 Python 辅助脚本。

- `fb-core` 和 `fb-wire` 无依赖。`fb-metrics`、`fb-image` 只依赖 `fb-core`，`fb-language` 只依赖 `fb-wire`。
- Rune 集中在 `fb-ui`，`windows` 只在 `fb-win` 的 `cfg(windows)` 下启用。`floatbean` 负责组装。改变依赖方向时同时检查传递依赖，避免核心逻辑测试带入 UI、系统接口或推理库。

[发布工作流](../../.github/workflows/release.yml)生成便携包、Inno Setup 安装包、资源清单和 `SHA256SUMS.txt`，发布前重新核对摘要。签名依赖证书配置。验收时另查实际签名、模型文件和断网安装结果。

### 分开评审规范和运行行为

评审更新器和擦除功能时，两个只读子代理分别检查规范和运行行为，独立提交发现的问题。修复后重查受影响的路径，尤其是异常返回和资源释放的顺序。评审轮数由发现的问题决定。

| 评审角度 | 要核对的问题 | 已发现过的遗漏 |
| --- | --- | --- |
| 规范与架构 | 实现是否符合产品约束、依赖方向和验收条件？ | 默认更新检查与原有零出站描述冲突。 |
| 行为与生命周期 | 谁拥有资源？取消、超时、迟到回执或重复提交时谁有权改变状态？ | 跨线程关闭 WinHTTP 句柄、UAC 取消前过早退出、全屏框选误清编辑预览。 |

改变出站或隐私约定时，一起核对[产品规范](../FloatBean.md)、[架构规范](../architecture/FloatBean-Architecture.md)和[回归矩阵](../development/regression-matrix.csv)的 P01。涉及遮挡和旧任务时再核对 C02 与 L03。

## 影响与验证

自动检查主要覆盖规则、Rune 和组件。真实桌面行为按 [Windows 复测清单](windows-retests.md)补证。签名候选、断网、锁屏和整机长稳按架构第 20 章分别记录 R3、R4 结果。没有设备或证据的项目保留未测状态。

当前工作流没有编译耗时门禁。[产品 Q6](../FloatBean.md) 和架构第 19 章要求同机、同命令比较热构建。每轮至少测 5 次。连续两轮中位数相对基线都增加超过 20% 且超过 100 ms 时，才触发阻止合并的条件。比较前核对并行度、缓存和 `CARGO_INCREMENTAL`。若工具链步骤注入 `CARGO_INCREMENTAL=0` 而基线使用增量构建，应先恢复基线环境再测。[历史计时报告](../reports/T21-runtime-performance.md)仅适用于其记录的环境。

模块拆分按职责和生命周期判断。回顾中超过千行的文件提示需要检查边界，CI 没有行数限制。历史候选的失败项及其证据见 [T23 报告](../reports/T23-release-candidate.md)，后续版本须在同一候选安装物上重新验收。

### Windows 无人值守任务的两个阻塞点

- PowerShell 清理非空目录时，单用 `Remove-Item -Force` 仍可能等待确认。先核对绝对路径和被 Git 忽略的文件。只有确认整个目录均为本次生成物时，才对该目录使用 `-LiteralPath`、`-Recurse` 和 `-Force`。
- 本地 HTTPS 推送曾因 Git Credential Manager 弹出交互提示。回顾中的开发环境改用已配置密钥的 SSH 远端。其他环境按已有凭据和远端配置选择认证方式。
