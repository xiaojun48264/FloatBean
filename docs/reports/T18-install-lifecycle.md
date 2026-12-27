# T18 安装生命周期记录

版本 `0.1.0`，验证方式为离线 Core 合同测试。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 干净安装资源完整性 | 通过 | `crates/fb-core/tests/install.rs`，实际字节 SHA-256、大小和资源版本校验 |
| 原位升级 | 通过 | `InstallLifecycle::begin_upgrade` 与 `commit_upgrade` |
| 中断回退 | 通过 | `interrupted_upgrade_rolls_back_without_losing_active_settings` |
| 卸载保留设置 | 通过 | `committed_upgrade_changes_version_and_uninstall_can_preserve_settings` |
| Windows 安装器文件替换 | 受阻 | 当前环境未提供签名安装器和交互式 Windows 安装会话 |

