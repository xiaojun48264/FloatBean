# 集成分支双轴代码审查

审查固定点为 `326f427`，范围为 `326f427..HEAD`，共 4 个集成提交、141 个文件。

## Standards

### P1 — 离线打包输出路径可能递归删除源目录

`scripts/New-OfflineBundle.ps1:13-18` 只拒绝输出目录等于源目录，然后直接对用户传入的输出目录执行 `Remove-Item -Recurse -Force`。当输出目录是源目录的父目录，或包含源目录时，脚本会先删除源目录，再读取资源并可能造成数据丢失。这个行为超出了打包工具的必要权限，也没有对应的回归测试。

修复要求是解析并规范化路径，拒绝输出目录包含源目录，拒绝源目录包含输出目录，并在删除前再次验证输出目录不是源目录或其祖先/后代。

### P2 — Clippy 风格警告（已修复）

初审时 `cargo clippy --workspace --all-targets --offline --locked` 报告了多个既有风格警告，主要是可合并的 `if`、冗余 `return`、常量分块和参数数量。提交 `4f94abb` 已清理可安全修复的项目。合并后的同一命令无 warning，保留的 `too_many_arguments` 与 `Result<(), ()>` 设计点没有被强行重构。

## Spec

### 历史 P0 — Marian 准确度（已转专项）

`docs/reports/FloatBean-Offline-Translation.md` 的历史 Marian 独立语料结果为英译中 14/100、关键项 1/20，中译英 22/100、关键项 3/20。设计要求为双向整体至少 95% 且关键项 20/20。当时降级已解除。[Hy-MT3 双向实测](Windows-Translation-Phase2.md)后按资源启用入口，准确度另验。I04 和发布结论见 [T23](T23-release-candidate.md)。

### P1 — I06/I07 真实硬件验收仍未完成

`docs/reports/FloatBean-Island-I01-I07.md` 明确当前仅有单屏 150% DPI 及隔离/模拟证据，物理多屏移动、拔屏恢复、独占全屏、真实全局热键和完整桌面取景尚未实测。代码测试覆盖了状态机和回归合同，但不能替代设计文档要求的实机矩阵。

### P1 — R3/R4 与标准安装生命周期尚未签署

`docs/reports/FloatBean-Screenshot-Safety.md`、`FloatBean-Editor-Monitor-Language.md` 和 `T18-install-lifecycle.md` 均保留真实 Windows 抓屏、剪贴板/文件/贴图、锁屏恢复、断网零出站、标准安装升级回退、模型资源许可和 8 小时稳定性待验收项。当前脚本合同测试通过，不能将其解释为 R3/R4 实机通过。

### Scope and evidence

本轮实现没有发现固定语料答案覆盖、伪造评测分数或放宽质量门。离线 bundle 仍使用 `declared-signature-unverified`，未声称存在真实 Authenticode 签名。完整工作区测试和架构检查通过，发布证据脚本按预期汇总为 `blocked`。

## 汇总

- Standards 轴：1 个 P1，P2 已在 `4f94abb` 修复。
- Spec 轴：1 个 P0，2 个 P1，均为尚未满足的发布/实机条件。
