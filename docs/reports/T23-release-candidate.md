# T23 发布候选复核 · 2026-12-29

**不发布。** main 7760708 加工作区改动，0.1.0，Windows x64，rustc 1.99.1。[产品第 18–21 章](../FloatBean.md)和[架构回归矩阵](../architecture/FloatBean-Architecture.md)共 26 项。以下结论限定在各行证据环境，不能合并为同一签名安装物的验收。未推送或发布。

[阶段二](Windows-Translation-Phase2.md)已实测 Hy-MT3-1.8B 双向翻译，入口依本地资源启用。旧 Marian 14/100、22/100 和当时的入口降级仅属[历史记录](FloatBean-Offline-Translation.md)。95% 与关键项 20/20 留给准确度专项，不冻结 R3/R4。英文 OCR 内容缺失另计正确性风险。

## 产品用例

首次观察与重试按时间排列，未注明复测的项目只有所列覆盖。编号对应原设计的前提与步骤。受阻表示完整条件缺证，失败表示已观察到不符合条件且未证明修复。组件测试和实机证据分列于来源报告。

| 编号 | 状态 | 已有证据、复测与缺口 |
| --- | --- | --- |
| I01 | 受阻 | [悬停总览](evidence/windows-desktop-20261229/before.png)与 250 ms 回归，冷启动前台连续输入和焦点待验 |
| I02 | 受阻 | [动效采样](FloatBean-Island-Visual.md)及定时器回归，缺新版 300/200/450 ms 返回序列逐帧复核 |
| I03 | 受阻 | [桌面](Windows-Desktop-Phase3.md)两种 Esc 回归，缺真实前台接收与主动逐层退出联合验证 |
| I04 | 受阻 | [通知](Windows-Desktop-Phase3.md)修复过期点击，截止时间回归通过，缺实机点击、忽略与聚焦 |
| I05 | 受阻 | [设置](Windows-Desktop-Phase3.md)六项顺序、重载有测试，缺磁盘和内存选择后真实重启动效 |
| I06 | 受阻 | [20 次单屏探针](evidence/windows-desktop-20261229/native.log)，缺三种多屏模式、全屏隐藏和拔屏恢复 |
| I07 | 受阻 | [托盘](evidence/windows-desktop-20261229/menu.png)可用，缺预占、改键只触发一次与二次启动组合 |
| M01 | 受阻 | [CPU 详情](evidence/windows-desktop-20261229/cpu.png)可翻页，八核 12.5% 和内存 62.5% 仅注入回归，缺同屏核对 |
| M02 | 受阻 | [监控](Windows-Desktop-Phase3.md)双卡注入与显存分列，缺实卡切换、缺温度和历史隔离核对 |
| M03 | 受阻 | [五类计数器](evidence/windows-desktop-20261229/live.log)已读，缺跨盘卷去重与 12/3 MB/s、75% 详情联验 |
| M04 | 受阻 | [监控](Windows-Desktop-Phase3.md)重置注入回归，缺 2 MB/s 后切真实网卡断点核对 |
| M05 | 受阻 | [90.64 秒](evidence/windows-desktop-20261229/long.log)暂停 8 秒并切频，五类各 42 点有缺口，未调系统时钟 |
| M06 | 受阻 | [换盘](Windows-Desktop-Phase3.md)同号替换仅注入，缺外接盘实插和温度权限降级 |
| C01 | 受阻 | [超时后取景成功](Windows-Capture-Phase1.md)，缺左副屏 150% 与主屏 100% 标尺四角和边界 |
| C02 | 通过 | [单屏编辑](Windows-Capture-Phase1.md)撤销重做后同版保存和复制，513000 像素一致。[阶段八复核](evidence/phase8/c02.txt)保存、剪贴板和另次贴图 PNG 字节一致 |
| C03 | 受阻 | [取消与重试](Windows-Capture-Phase1.md)剪贴板不变，错误路径后换路径成功，只读文件回归通过，缺只读目录 ACL |
| C04 | 失败 | [首贴失败、重试出现](Windows-Desktop-Phase3.md)，150% 初始尺寸异常，换算修复仅单测，未确认双击复位及跨屏。五张上限与第六张选择有实测 |
| L01 | 受阻 | [双向与钉住](Windows-Translation-Phase2.md)、[隔离安装推理](T20-language-privacy-r4.md)，缺签名候选整机断网连续审计，英文长句失败见 Q01 |
| L02 | 受阻 | [受保护输入与手输](Windows-Translation-Phase2.md)通过，缺真实切窗及剪贴板序号对照 |
| L03 | 受阻 | [撤权](T20-language-privacy-r4.md)补编码后复核，临时文件、剪贴板和贴图回滚通过，缺系统调用中竞态及连续改语言联验 |
| L04 | 受阻 | [空白、损坏、取消](Windows-Translation-Phase2.md)及[中断恢复](T20-language-privacy-r4.md)有覆盖，缺运行中换包及全程出站观察 |
| S01 | 受阻 | [16 秒预览相同](Windows-Desktop-Phase3.md)，缺 T 前后指定峰值与 20 秒换设备、改文后导出 |
| S02 | 受阻 | [取消曲线](evidence/windows-desktop-20261229/off.png)与 18 秒冻结分开测，缺译文联动及暂停至空历史实机检查 |
| P01 | 受阻 | [容器 94 次采样无命中](T20-language-privacy-r4.md)，缺整机零发送、真锁屏解锁、异常退出重启和文件留存 |
| A01 | 受阻 | [键盘语义及双倍布局回归](Windows-Desktop-Phase3.md)，缺系统高对比、200%、读屏和纯键盘翻译 |
| Q01 | 失败 | [性能原始记录](T21-runtime-performance.md)三组各 51 次英文 OCR 首尾词未同时命中，英译中热 P95 5.133→4.505 秒仍超 3 秒。两组各 8 小时 240 轮仅组件覆盖 |

本阶段复看[脱敏保存图](evidence/windows-capture-20261229/saved.png)，可见红色箭头、中文标注和黑色实心遮挡。没有重新采集桌面。26 项中仅 C02 在单屏范围通过，23 项受阻，C04 与 Q01 失败。

## 层级、设备和试用

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| R0 | 通过 | [规则回归](evidence/phase8/R0.json) |
| R1 | 通过 | [Full 与验证工程](evidence/phase8/R1.json) |
| R2 | 通过 | [工作区默认测试](evidence/phase8/tests.log)，忽略项不计通过，另见 T20 故障注入 |
| R3 | 受阻 | [Windows 单屏](T19-desktop-r3.md) GTX 1650 SUPER、3840×2160、150%。首帧超时修复待冷启动复测，托盘系统面板残留、首贴、多屏和辅助功能未关闭 |
| R4 | 受阻 | [安装](T18-install-lifecycle.md)、[隐私](T20-language-privacy-r4.md)、[性能](T21-runtime-performance.md)分环境执行，缺同一正式安装物全流程及兼容性证明 |
| U01 | 受阻 | 无有效试用记录，三个任务均未执行，误分享次数未知 |
| V01 | 受阻 | [原片对照](FloatBean-Island-Visual.md)为验证宿主，横滑旧底色、曲线图例及修复后新版实机录制待复核 |

[其他平台](Native-Capture-Phase4.md)仅 Xvfb 隔离取景有实跑。物理 X11、Wayland Portal/PipeWire 授权撤权、Mac 签名与录屏权限及 Retina 待验。

试用需覆盖四类目标人群共 8 人，分别无提示找到指定磁盘、框选读懂报错、只分享遮挡后的图和指定曲线。按匿名编号记录每项独立完成、停顿、提示、误操作与误分享，三项各至少 7 人独立完成且误分享为零。自动化结果不计人数。

## 复核方式

在仓库根目录分别运行 scripts/Test-R0.ps1 和 scripts/Test-R1.ps1（-Offline -Workers 4），再运行 cargo test --workspace --locked --offline -j 4。三者覆盖重叠。R0、R1 均退出 0，验证工程 17+3 通过。工作区 370 通过、0 失败、17 忽略，日志只保留测试行。Cargo.lock SHA-256 为 C7B7926812B4351694AE50B582D81771AC596211C6F4603EE5ABB36754B3B4CB。运行 scripts/Test-ReleaseEvidence.ps1 后，以 scripts/Collect-ReleaseEvidence.ps1 -OutputPath artifacts/release-evidence.json 汇总。[快照](evidence/phase8/release.json)包含 T18–T21 和本页，共 51 行，11 通过、36 受阻、4 失败，含跨报告重复风险。单独提供部分报告不能放行。-AllowBlocked 仅容许受阻时采集，失败、未知和未运行仍返回非零，不能授权发布。
