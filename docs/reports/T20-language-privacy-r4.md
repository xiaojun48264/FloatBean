# T20 离线语言与隐私 R4 记录

版本 `0.1.0`，断网合同验证通过。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 英译中、中译英固定语料 | 失败（质量门阻断） | [离线翻译报告](FloatBean-Offline-Translation.md)：英译中 14/100、关键项 1/20；中译英 22/100、关键项 3/20，均未达到整体 95% 与关键项 20/20 的门槛。结果卡和翻译入口继续降级 |
| 划词受保护输入与空选区 | 通过 | `fb-core/tests/selection.rs`、Windows UIA worker 流程 |
| 任务取消、迟到回包和重启票据 | 通过 | `fb-language/tests/tasks.rs` 11 项队列与离线桥测试 |
| 出站请求和诊断脱敏 | 通过 | TranslationService `network_accessed == false` 与诊断测试 |
| 标准安装后真实断网会话 | 受阻 | 当前环境没有可留存的标准安装包和独立 Windows 断网会话 |

