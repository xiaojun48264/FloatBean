# T20 离线语言与隐私 R4 记录

**2026-12-29 阶段六部分通过，R4 未签收。** Windows x64，7760708 加工作区改动。复用阶段五 Debug 包，只对独立 TestId 安装的语言进程实测。桌面修复在当前源码回归，未重新签包。未改变宿主网络、桌面锁定状态、输入或剪贴板。准确度另验。

[脱敏测试记录](evidence/windows-privacy-20261229.txt) · [安装包摘要](evidence/windows-install-20261229.txt) · [阶段二受控原图](Windows-Translation-Phase2.md)（[遮挡](evidence/windows-translation-20261229/finalmask.png)、[受保护控件](evidence/windows-translation-20261229/protected.png)）。阶段六全程无界面，未新增桌面截图。

| 用例 | 本次证据 | 仍需实机验证 |
| --- | --- | --- |
| L01 | 无网络能力的 Windows AppContainer 运行管道客户端和安装后的子进程。合成中文、数字、英文通过 OCR，遮挡后只识别未遮挡英文。Hy-MT3 两方向均返回目标语言。 | 同一签名候选整机离线、桌面钉住及连续网络审计 |
| L02 | 快捷键入队时记录活动窗口、焦点控件、进程和线程标识。查询前后复核，焦点变化时放弃提交并提示手输。原有 UIA 元素检查保留。注入查询前和查询后变化均无语言任务。 | 真实应用快速切窗、同 HWND 内切换虚拟控件及剪贴板序号核对 |
| L03 | 修复编码完成时未复核授权。强制编码完成、临时文件同步后撤权，旧字节被拒绝，原文件保留，无暂存残留。剪贴板忙时撤权、迟到贴图回执回滚、改文和遮挡失效回归通过。 | 适配器内部进入系统调用后的竞态、完整桌面连续改语言并导出 |
| L04 | 冷加载取消并立即重试通过。只强制终止本次隔离路径的新语言子进程，旧工单失败，新进程更换代次后重试成功，无重复回包。 | 运行中更换模型后的托盘状态、主程序异常退出和重启 |
| P01 | 修复锁屏清空后旧通知从通道回流，按锁屏代次过滤，保留资源不可用判定。冻结帧、结果面板、贴图、解锁主动恢复及诊断脱敏通过组件测试。 | Windows 真锁屏、解锁及重启，核对未提交文件、已保存图片、诊断和所有进程出站 |

## 隔离对照与复测

宿主能连接临时回环监听器。首次断言只接受拒绝访问，实测容器返回 Winsock 10060 超时。复测要求同一端口无待接连接，且只接受 10013 或 10060。四组工作负载按安装路径筛选语言进程，约每 100 ms 加命令耗时采样 TCP/UDP 端点，分别取得 1、34、28、31 次，均未观察到端点。短连接、被拒绝的请求、系统代理和桌面进程不在证明范围。此结果不能签署全流程零出站。

1. 在仓库根目录的 x64 MSVC 开发环境编译 `cl /std:c++17 /EHsc /Fo:target\offline_container.obj /Fe:target\offline_container.exe scripts\verification\offline_container.cpp userenv.lib advapi32.lib`。
2. PowerShell 7 使用新 GUID 调用 [隔离安装](../../scripts/Install-WindowsBundle.ps1) 的 Install，指定 TestId、target/phase5-check1 和上述已核对的清单摘要。执行 [Test-WindowsOffline.ps1](../../scripts/Test-WindowsOffline.ps1) 并传入同一 TestId。测试逐项创建临时容器、授予隔离目录读取执行权并清理。最后以同一 TestId 卸载。本轮已确认安装目录消失。
3. `cargo test --offline --locked --workspace` 通过 370，失败 0，忽略 15。上面的隔离实测单独运行其中五项，未计入 370。

## 原合同验证记录 · 0.1.0

历史 Marian 结果单列，不计入发布硬门。[离线翻译报告](FloatBean-Offline-Translation.md)：英译中 14/100、关键项 1/20；中译英 22/100、关键项 3/20，均未达到整体 95% 与关键项 20/20 的门槛。当前 Hy-MT3 入口已启用。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 划词受保护输入与空选区 | 通过 | `fb-core/tests/selection.rs`、Windows UIA worker 流程 |
| 任务取消、迟到回包和重启票据 | 通过 | `fb-language/tests/tasks.rs` 11 项队列与离线桥测试 |
| 出站标志和诊断脱敏 | 组件通过 | TranslationService `network_accessed == false` 与诊断测试 |
| 标准安装后真实断网会话 | 受阻 | 当前环境没有可留存的标准安装包和独立 Windows 断网会话 |

