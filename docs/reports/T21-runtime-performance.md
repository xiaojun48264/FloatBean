# T21 · 阶段七性能、长稳与 T22 编译隔离

2026-12-29，0.1.0 工作树。**Q01、R4 未签收。** 英译中重复超预算，英文 OCR 有误识别。两组长稳分别测试 Windows 监控与隔离 X11 取景。两组不能拼成 Windows 发布版端到端结果。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 本地 Q6 | 通过 | [基线](../architecture/verification/results/production-baseline.csv) · [首轮](evidence/phase7/sample.csv) · [复测](evidence/phase7/recheck.csv) · [比较报告](evidence/phase7/q6.json) |
| Windows 语言服务延迟基线 | 通过 | 真实 Release 子进程，冷、热分列，保留内容检查失败 |
| 英文 OCR 首尾词校验 | 失败 | 三组各 51 次均未同时命中 garden 和 soon |
| 英译中 3 秒目标 | 失败 | 两轮热 P95 为 5.133 s、4.505 s。延迟作为优化基线，不代替正确性判断 |
| Windows 监控与内存帧长稳 | 通过 | 28800.01 秒，28800 条计数器记录，240 轮，缺组 0，崩溃 0 |
| X11 隔离原生取景长稳 | 通过 | 28800.00 秒，240 轮，失败 0，崩溃 0 |
| Windows 正式安装物全进程及桌面入口 | 受阻 | 缺指定基准机、受控交互桌面、相同签名候选及多设备验证 |

## 测量环境

Windows x64，i5-13600KF，14 核 20 线程，31.82 GiB 可见内存，GTX 1650 SUPER 驱动 32.0.16.2147，GameViewer 虚拟显示驱动 15.6.5.199。系统枚举 1024×768 和 3840×2160，无本轮 DPI 实测。未切换显示、输入、网络或锁屏。非设计指定 4 核 8 线程、16 GiB、集显单屏 1080p。Rust/Cargo 1.99.1 MSVC，PowerShell 7.7.0。WSL Ubuntu 26.04 Xvfb 640×360×24 仅渲染测试卡。

## 编译与 CI

- 原隔离副本漏掉图标、内嵌预览及两个引擎的编译输入。首次 WSL 构建缺锁定 Rune、Marian identity.rs 和其间接引用。复用本机锁定缓存后补齐文件。[Measure-Build](../../scripts/Measure-Build.ps1)只复制所需资源，在副本中统一清单和锁文件换行，计入 TSV、平台助手、资源和编译参数摘要。工作树与模型权重不参与源码变体写入。
- 修复多路径参数、品牌资源、语言引擎及 fb-image → fb-win 的反向依赖。Full 原先将整套桌面测试计入核心。[新基线元数据](../architecture/verification/results/production-baseline.json)和两轮同名 JSON 对应三个独立目录，Full、单任务、每个热场景 5 次，各 53 条，均成功。旧基线在 Git 7760708 中，输入与口径不同，不做同比。
- 冷核心仅 fb-core、fb-image、fb-metrics、fb-wire 四包，14.63 s。冷检查 121.54 s，冷开发构建 270.54 s，只描述冷样本。核心编辑单测中位 6.661 s，UI 编辑构建中位 5.784 s，重建桌面入口，均无 Rune 重编。热受影响包原被比较器漏算，修复后 296.5 → 592.8 → 284.6 ms，首轮超过 20% 且超过 100 ms，复测恢复。已修复复测恢复后仍提示重测的问题。其余 8 组未持续越线。
- Cargo 单元时长合计、终端可链接目标单元时长、存在等待的时间区间、测试命令扣除构建路径的余量及命中缓存的命令墙钟时间为代理指标，存在重叠。link_ms 包含目标编译，不能当成独立链接器耗时。未测远端缓存下载。Q6 使用墙钟中位数。CI 从基线读取并行度与轮次，分开执行纯逻辑和桌面检查，上传 CSV 和 JSON。未推送，未触发远程 Actions，托管机与本机的绝对时延不可直接等同。
- 发布汇总原将说明表当成验收表，且漏报没有结构化状态的报告。修复后只解析状态表，缺表、部分通过和组件通过仍受阻，未知状态失败。历史 Marian 质量数据移出硬门。

## Windows OCR 和翻译

[测试入口](../../crates/floatbean/tests/language_process.rs)用调试版管道客户端分别启动新的 Release 工作者。每项第 0 次含子进程启动与协议握手，翻译另含模型校验与加载。后续同代次 50 次，最近秩 P95 为排序第 48 个。新进程不代表磁盘缓存冷却。计时从构造请求到收到结果并做轻量检查。OCR 使用 1280×720、8 行共 80 英文词，翻译输入为原始英文，不串联错误的 OCR 输出。内容不写入原始样本。

- [初测](evidence/phase7/language1/language.csv)及[资源](evidence/phase7/language1/worker.csv)。OCR 冷 226.824 ms、热 P95 166.172 ms，原口径 ok 包含首尾词检查，51 次均失败。翻译冷 7.948 s、热 4.521 s。
- [复测一](evidence/phase7/language2/language.csv)及[资源](evidence/phase7/language2/worker.csv)。OCR 冷 187.328 ms、热 166.919 ms，翻译冷 8.325 s、热 5.133 s。
- [复测二](evidence/phase7/language3/language.csv)及[资源](evidence/phase7/language3/worker.csv)。OCR 冷 207.789 ms、热 239.633 ms，翻译冷 7.883 s、热 4.505 s。
- 复测分开记录非空响应 ok 和 content_check。两轮共 204 次请求均返回，OCR 102 次均未通过首尾词检查。机器只见 zh-cn OCR，诊断中末词被读为 s 00 n，另有中英文混淆。保留错误，待英语 OCR 能力及混排回归。未安装系统语言包。翻译 153 次均返回中文，未验证语义准确率。固定语料质量另验。后续资源优化应拆分模型校验、推理首词和逐词生成耗时，按原输入复测。
- 约每 200 ms 按路径及启动时间筛选语言进程，2950 个样本，最大工作集 1926086656 字节，最大私有提交 1702617088 字节，最多 384 个句柄。私有提交不同于私有工作集。未合计 GUI、GPU 或队列。Hy-MT3-1.8B ORT INT4 v1 的 15 项资源大小和 SHA256 均匹配。fb-language.exe SHA256 为 282F801554ADB86C327023C8E9C5BE01B0D1065C213D44FBADEE93686347C76D，fb_win.dll 为 A8FDC02C59FE516067D1292706102D3D64DD1938FEBDC2C1772B4D29C28A82EA。

## 复现

在有锁定依赖缓存、Windows OCR 和已准备资源的独立环境运行。下例 Worker 目录需同时含同版本 fb_win.dll 和 language/hy-mt3。每轮使用空输出目录。

~~~powershell
cargo build --release --locked --offline -p fb-language -p fb-win
./scripts/Measure-Language.ps1 -Worker ./target/phase7/fb-language.exe -OutputDirectory ./target/lang-run
./scripts/Measure-Build.ps1 -Scope Full -Rounds 5 -Workers 1 -OutputDirectory ./target/build-run
./scripts/Measure-WindowsSampler.ps1 -OutputDirectory ./target/sampler-run
~~~

另一个终端在采样进程预热至少两分钟后执行 ./scripts/Measure-SamplerWindow.ps1 -SamplerDirectory ./target/sampler-run 。WSL 内执行以下命令，保留进程退出状态与完整计时。只在独立虚拟屏运行。

~~~sh
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 FB_XVFB_SOAK_CSV="$PWD/soak.csv" xvfb-run -a -s "-screen 0 640x360x24" python3 scripts/verification/x11_fixture.py card.png
~~~

Measure-RuntimePerformance 的 process_create_ms 只覆盖创建进程，Run-StabilityLoop 只覆盖重复启动退出。两者不再称为客户端就绪或长稳。仍缺启动到托盘及热键就绪 30 次、悬停首帧与区域取景各 100 次、1080p 译文加五曲线至系统剪贴板确认 50 次、全进程常驻和同一候选 8 小时桌面闭环。
## 本机 CI 与常驻采样

[本地检查摘要](evidence/phase7/checks.log)记录格式、全目标检查、工作区测试、架构、受影响包、R0、R1、构建测量、双阈值、离线包、运行时脚本、证据汇总及验证工程比较共 13 组，退出码均为 0。工作区 370 通过，17 默认忽略。各检查有重叠，不能累加。脚本回归覆盖恢复后不误报、连续越线阻断和无效数据失败。

Windows 监控测试进程预热超过 2 分钟后，单独取两个十分钟窗口，各 600 条。CPU 以进程累计 CPU 时间差除以墙钟差和 20 个逻辑处理器。CIM 只读取该进程的私有工作集。

- [首次](evidence/phase7/window1.csv)均值 0.096%、6.34 MiB，6 条请求迟到至少 1 秒，最迟 4452 ms。
- [改用原始计数器复测](evidence/phase7/window2.csv)均值 0.135%、2.74 MiB，2 条请求迟到至少 1 秒，最迟 2219 ms。保留请求和返回时刻。

两个窗口包含定期内存帧循环，存在补采，且没有运行托盘、Rune 窗口和语言进程。上述均值仅用于定位监控开销，无法签收整机常驻预算。后续在专用机上使用独立采样器，复核每秒时间戳与全进程合计。

## 八小时组件验证

两组均在同一进程内完成各自的 240 轮，每小时 30 轮，正常退出。Windows 监控进程的首末小时私有工作集中位数为 7.621 和 2.805 MiB，变化 −4.816 MiB，句柄由 252 降到 250。采样读取 P95 8.558 ms。X11 测试进程首末小时私有驻留内存中位数均为 22.980 MiB，文件描述符始终为 5，取景至关闭 P95 107 ms。后者不含桌面快捷键和首帧呈现，不能用来签收区域取景 250 ms 目标。

[Windows 每秒记录](evidence/phase7/ticks.csv) · [Windows 关闭后资源](evidence/phase7/idle.csv) · [X11 原始记录](evidence/phase7/soak.csv) · [退出记录](evidence/phase7/exit.log) · [统计](evidence/phase7/soak-summary.json)

![Xvfb 首次受控裁切](evidence/phase7/card.png)

隔离屏幕首帧导出 608×328 PNG，目视确认上蓝下绿、文字正向且完整。每轮检查输入的尺寸和首尾像素、框选前禁止编码、裁切后 PNG 尺寸及关闭状态。仅首轮落图。Windows 组件每秒读取实际五类计数器，每两分钟用同一快照生成趋势与冻结数据，经过内存后端取景、编辑器创建、取消和释放。未访问用户桌面像素。组数只在取景时检查，其他行填 0。两端取景后约十秒取资源样本，按每小时 30 个值求中位数。Windows 使用 WorkingSetPrivate，Linux 使用 smaps_rollup 的 Private_Clean 加 Private_Dirty。句柄与文件描述符各自统计，不跨系统比较。

将退出记录和三个 CSV 放在同一目录，用 python scripts/verification/check_soak.py docs/reports/evidence/phase7 复核。实测 Windows 未退出时脚本拒绝了不完整证据。单个进程退出、改换 PID、缺轮次、组数不足或增长超过 20 MiB 均不能通过。缺 Windows 原生 DXGI、UI 纹理、队列深度、语言进程联动及签名安装物验证。

## 运行时资源专项补测

[受控对照、回归与原始数据](Runtime-Resources.md)记录了 Windows OCR 大图内存优化和 Hy-MT3 空闲退出。4K 工作进程峰值工作集下降约 63 MiB。保留阶段七英语卡失败、翻译延迟超预算及全进程常驻待验结论，Q01 仍失败。
