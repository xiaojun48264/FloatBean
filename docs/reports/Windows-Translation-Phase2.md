# 阶段二 · Windows 离线翻译实机验收

后续进展见[阶段三复核](Windows-Desktop-Phase3.md)。下文保留本阶段当时的验收状态。

2026-12-29，基于 7760708 及阶段一工作区。Windows x64 单屏 3840×2160，150%，Debug。**本机核心流程通过，L01–L04 部分验收，R4 未签收。** 使用测试窗、模拟系统按键和鼠标输入操作实际桌面客户端，无内置测试入口。证据为屏幕原像素裁剪，均为自建样例。未切断整机网络，未抓包。

## 结果与证据

| 场景 | 实机操作和结果 |
| --- | --- |
| 英文截图 | Alt+Shift+T 拖选预览后 Enter。1148×208 选区内的 Please open the window. 得到[请打开窗户。](evidence/windows-translation-20261229/finalocr.png) |
| 中文截图 | 同流程，1162×168 的“今天天气真好。”得到 [The weather is really nice today.](evidence/windows-translation-20261229/zhocr.png) |
| 划词 | 测试框 Ctrl+A 后按 Alt+Shift+D，主窗口查看[英文选区结果](evidence/windows-translation-20261229/card.png)。[中文选区](evidence/windows-translation-20261229/zhselect.png)同样触发，重新唤起主窗口点「查看译文」得到[英文结果](evidence/windows-translation-20261229/zhcard.png)。成功不自动抢焦点。 |
| 受保护输入和手输 | 在只含假数据的密码框全选后触发划词，显示[空白手动输入卡](evidence/windows-translation-20261229/protected.png)，当时未启动语言进程。切换为中文 → 英文，逐字输入中文，[得到英文](evidence/windows-translation-20261229/newmanual.png)。未读取真实密码或调用全局复制。 |
| 取消和恢复 | 手动终止本轮空闲语言子进程。再次提交后在冷加载中点取消，原文保留，过两秒仍[没有迟到译文](evidence/windows-translation-20261229/cancelled.png)。新进程重试[成功](evidence/windows-translation-20261229/recovered.png)。自动化另覆盖取消后立即提交。 |
| 钉窗 | [修复前](evidence/windows-translation-20261229/pin.png)标题与灵动岛重叠。新钉窗距顶 88 逻辑像素，[修复后](evidence/windows-translation-20261229/newpin.png)标题、复制和关闭均可见，独立关闭后继续划词。 |
| 遮挡 | 末尾涂黑后旧结果失效。[旧背景残影](evidence/windows-translation-20261229/mask.png)改为[不透明底色](evidence/windows-translation-20261229/finalmask.png)。再按快捷键，[重译](evidence/windows-translation-20261229/masked.png)为“请打开风=”，[仅提取](evidence/windows-translation-20261229/extract.png)出现残缺单词。记录为遮挡后内容变化，译文不计准确。完全遮挡后[无文字且支持手输](evidence/windows-translation-20261229/blank.png)。 |
| 同大小损坏 | 独立副本将 chat_template.jinja 的首字节换为空格。快捷键截图后[保留 OCR 原文，禁用翻译](evidence/windows-translation-20261229/damaged.png)，普通导出命令仍可见。未改动正常安装目录。 |
| 取景重试 | 遇到两次静止画面取景超时，最后一次在启动约一秒触发。[提示](evidence/windows-translation-20261229/timeout.png)点重新取景后[框选恢复](evidence/windows-translation-20261229/retry.png)，随后取得英文截图译文。阶段三需复查首帧，尚未确定是隐藏确认还是抓帧时限。 |

## 修复与复现

- 首测真实管道返回 Unavailable。模型目录原有 6 项，从本机缓存补齐 ORT 1.32.0、GenAI 0.20.0 及许可证，准备脚本验证 15 项后仍失败。旧校验函数对 abc 得到 ff367e4d…，漏更新状态变量。改用 Windows CNG 分块校验，标准向量通过。握手只核对文件元数据，首次翻译校验全部摘要，双向共享一个模型实例。OCR 可独立启动。
- 首次成功推理返回提示、原文和译文。按包内模板构造提示，只解码新增词元，检查生成参数与空结果。评测加载计时移至真正打开引擎之前。未重算独立语料，保留[历史测量](FloatBean-Offline-Translation.md)，95% 与 20/20 留待专项。
- 划词失败原先只更新隐藏主窗的状态。现用同一代次反馈打开空表单。语言进程拒绝资源后桌面同步关闭翻译能力。取消超时原先会连带丢弃下一任务，改为只将未发送队列交给新进程。已取消任务不重放。
- 缺包测试改用独立目录，避免本机安装影响断言。全量测试首次缺少可见编辑器导致 editor_header 失败，打开后重测，最终[372 项全部通过](evidence/windows-translation-20261229/tests.log)。架构与格式检查通过。Clippy 保留 fb-win 的 copy_crop 参数数量警告。未推送。

本机已备好 artifacts/hy-mt3-genai-cpu-int4-v3 和 artifacts/hy-mt3-runtime。准备脚本会重建目标资源目录。工作区全量含忽略项测试需要在交互桌面打开截图编辑器，测试时使用独立副本运行客户端，避免锁住 Cargo 产物。

```powershell
./scripts/Prepare-HyMt3.ps1 -Offline
cargo build --locked --offline -p fb-language -p fb-win -p floatbean
cargo test --locked --offline -p fb-language --test child_client -- --include-ignored --nocapture
cargo test --workspace --locked --offline --no-fail-fast -- --include-ignored
```

## 后续交接

阶段三复测首帧、失败重试后的主窗收起、通知点击和物理多屏。阶段五检查标准安装、分发许可和修复安装。阶段六验证真实断网、零出站、锁屏、焦点切换竞态、剪贴板不变、导出各阶段强制晚到以及资源更换后的托盘状态。本轮未对这些项目签收。阶段七测 Release 冷热启动与内存，Debug 工作集曾约 1.78 GB，非峰值或私有内存基线。视觉专项复查主窗口切换时的淡出残影和长文滚动。
