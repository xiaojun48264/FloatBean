# T18 安装生命周期记录

2026-12-29 阶段五部分通过。Windows x64、PowerShell 7.7、Debug 0.1.0、协议 1。[脱敏执行日志](evidence/windows-install-20261229.txt)记录包摘要、管道结果、目录切换、Core 6 项测试及签名状态。全程使用命令行，没有操作用户桌面、注册表或现有安装。无安装 UI 截图。

## 复现

在仓库根目录运行。前两步用于准备构建和本地资源，已有完整 Debug 产物时从测试开始。准备脚本会重建 Debug 的 Hy-MT3 目录。

```powershell
cargo build --locked --offline -p floatbean -p fb-language -p fb-win
pwsh -NoProfile -File scripts/Prepare-HyMt3.ps1 -Offline -Profile debug
cargo test --locked --offline -p fb-core --test install
pwsh -NoProfile -File scripts/Test-OfflineBundle.ps1
pwsh -NoProfile -File scripts/Test-WindowsBundle.ps1
```

## 实测与边界

| 路径 | 观察 |
| --- | --- |
| 新装 | New-WindowsBundle.ps1 只打包 floatbean.exe、fb-language.exe、fb_win.dll 和 [15 项固定资源](../../engines/hy-mt3/files.sha256)。安装器先核对清单摘要、协议、资源版本、长度与 SHA-256，再复制到 staging 复验。新装后从 active 启动语言进程，真实管道双向翻译通过。 |
| 分发材料 | 随包核对 Tencent Hy-MT3 LICENSE.txt 中的 Apache-2.0 声明、[转换及量化说明](../../engines/hy-mt3/NOTICE.md)、ORT 1.32.0 与 GenAI 0.20.0 各自的 MIT LICENSE 和 ThirdPartyNotices.txt。此次只核对文件及摘要，正式分发审核待办。 |
| 缺陷与复测 | 原通用校验漏列隐藏文件，现枚举隐藏项并拒绝重解析点、保留名与不安全路径。Test-OfflineBundle.ps1 新增隐藏 DLL 回归通过。Windows 测试替换清单、等长清零模板均被拒绝，旧包仍为 0.1.0。 |
| 升级和回退 | 在 target/installer-随机标识 内实际切换目录。0.1.0 → 0.1.1 → 0.1.0 成功。仅修改包版本，程序字节相同。安装器在切换前检查本目录进程，不主动结束编辑。 |
| 中断 | 将 active 改名为 previous，留下只有清单的 staging，调用 Recover 恢复 0.1.0 并清除暂存。恢复在下次运行安装器时执行。未实际断电或强杀。 |
| 卸载 | 仅清除受管包文件。设置和导出哨兵原样保留，测试结束后清理临时目录。真实设置迁移和用户导出待验。 |
| 签名 | 安装与校验脚本、三个自有二进制均为 NotSigned。正式入口用无效指纹实测拒绝。未获指定发布身份和正式凭据，未使用本机证书签名。 |

## 正式复测要求

先签署两个脚本及三个自有二进制，再按 Release 构建运行 New-WindowsBundle.ps1。独立可信渠道提供发布证书指纹与该版本 manifest.json 的 SHA-256，运行前从外部验证脚本。包内 signature 仍是声明。Install-WindowsBundle.ps1 的正式路径检查 Authenticode 有效性及发布者指纹。TestId 仅用于仓库 target 下的无签名隔离测试。

正式入口以 Action Install、BundleDirectory、ManifestSha256、PublisherThumbprint 安装到当前用户 Programs/FloatBean/active。Rollback 使用前版摘要，Recover 使用预期恢复版本摘要，Uninstall 仍需发布者指纹。当前为 PowerShell 安装脚本，尚无系统卸载项。保留上一版用于回退。

正式签收仍需可信发布源、有效签名正例、两套真实版本与默认配置兼容性、编辑占用和强制中断、系统自启与热键、桌面启动及卸载重装。阶段六另验独立断网和出站流量。此处测试不能签收 R4。

## 阶段八汇总

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| Debug 隔离安装与恢复 | 通过 | [安装日志](evidence/windows-install-20261229.txt)，同字节包目录切换 |
| 正式生命周期 | 受阻 | 未签名，缺真实跨版本升级回退、设置迁移、系统卸载及重装 |
