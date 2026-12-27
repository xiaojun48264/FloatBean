# T23 发布候选硬门记录

版本 `0.1.0`，候选分支为 `integration/all-issues`。

已关闭的硬门包括离线资源完整性、固定语料质量、旧票据失效、遮挡后的不可逆提交保护、划词密码框回退和协议版本校验。T18 至 T21 的真实安装器、交互桌面和 8 小时实机项目保留为受阻记录，证据分别见对应报告。

发布结论为 **不发布**。原因是 R3/R4 实机证据和签名安装器尚未提供。该结论保留已知风险，不使用演示数据替代实测。

机器汇总入口为 `scripts/Collect-ReleaseEvidence.ps1`。CI 可以使用 `-AllowBlocked` 生成保留阻断项的 JSON。省略该开关时，`failed` 或 `blocked` 状态返回非零退出码，作为发布硬门。离线 bundle 校验脚本不会把 manifest 中的声明字符串当作证书签名，当前报告中的 `signature_status=declared-signature-unverified` 仍然阻断真实签名安装器验收。

