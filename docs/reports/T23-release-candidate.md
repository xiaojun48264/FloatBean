# T23 发布候选硬门记录

版本 `0.1.0`，候选分支为 `integration/all-issues`。

离线资源完整性、旧票据失效、遮挡后的不可逆提交保护、划词密码框回退和协议版本校验等硬门已完成。翻译固定语料质量仍是发布阻断，详见 [离线翻译报告](FloatBean-Offline-Translation.md)，当前英译中为 14/100（关键项 1/20），中译英为 22/100（关键项 3/20），未达到整体至少 95% 且关键项 20/20 的门槛。翻译结果卡和翻译入口继续降级。

发布结论为 **不发布**。原因是 R3/R4 实机证据、签名安装器和翻译质量门尚未提供。该结论保留已知风险，不使用演示数据替代实测。

机器汇总入口为 `scripts/Collect-ReleaseEvidence.ps1`。CI 可以使用 `-AllowBlocked` 生成保留阻断项的 JSON。省略该开关时，`failed` 或 `blocked` 状态返回非零退出码，作为发布硬门。离线 bundle 校验脚本不会把 manifest 中的声明字符串当作证书签名，当前报告中的 `signature_status=declared-signature-unverified` 仍然阻断真实签名安装器验收。

