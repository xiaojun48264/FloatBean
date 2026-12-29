# 浮豆分阶段执行与验收

起点为 main 的 7760708。每行在独立的本地项目会话执行。每阶段记录代码改动、环境、复现步骤、失败与复测、证据链接和遗留项，更新本表、[任务清单](FloatBean-Remaining-Tasks.md)及相关报告。实机无法覆盖的场景单列为待验，不能用模拟结果签收。

| 阶段 | 范围 | 状态 | 报告 |
| --- | --- | --- | --- |
| 1 | Windows 三入口截图、框选、编辑、复制、保存、贴图、异常恢复与视觉核对 | 三入口单屏有实测，阶段三补齐两处点击，多屏待验 | [阶段一实测](Windows-Capture-Phase1.md) · [桌面验收](T19-desktop-r3.md) |
| 2 | Hy-MT3-1.8B 离线双向翻译、OCR、划词与结果卡 | Windows 双向主流程通过，首帧偶发超时转 R3，安装断网与隐私转 R4 | [阶段二实测](Windows-Translation-Phase2.md) · [翻译](FloatBean-Offline-Translation.md) |
| 3 | 灵动岛、监控、性能曲线、无障碍与 R3，复核[阶段一 C01–C04 待验项](Windows-Capture-Phase1.md) | 单屏点击与五类计数器通过，冷启动、首贴、混合 DPI 和系统无障碍待验，R3 部分验收 | [阶段三实测](Windows-Desktop-Phase3.md) · [桌面验收](T19-desktop-r3.md) |
| 4 | macOS ScreenCaptureKit 和 Linux PipeWire、Wayland、X11 原生截图 | X11 隔离屏幕通过，Mac 与 Wayland 实机待验 | [阶段四](Native-Capture-Phase4.md) |
| 5 | 安装、资源完整性、签名、升级、回退与卸载 | Windows 隔离安装、双向翻译和文件切换通过，签名及跨版本实机待验 | [安装](T18-install-lifecycle.md) |
| 6 | 离线语言、隐私安全与 R4 | 隔离断网 OCR、双向翻译、进程中断恢复和竞态回归通过，真实锁屏及连续网络审计待验 | [隐私](T20-language-privacy-r4.md) |
| 7 | CI、编译隔离、性能基线与 8 小时稳定性 | 本地 Q6 通过，两组组件各实跑 8 小时 240 轮。OCR 内容失败、英译中超预算，Windows 正式桌面与远程 CI 待验 | [性能](T21-runtime-performance.md) |
| 8 | 26 项用例、R0–R4 证据、可用性和发布候选结论 | 复核完成，1 项单屏通过、23 项受阻、2 项失败。无试用记录，不发布 | [发布](T23-release-candidate.md) |
| 专项一 | 生产翻译准确度及英文 OCR 复核 | 英中 31/100、关键 5/20，中英 36/100、关键 7/20。两向未达标，OCR 失败复现 | [实测与逐条证据](Hy-MT3-Quality.md) |
| 专项二 | 编辑器、贴图菜单、截图译文卡和灵动岛 | 4 组离屏前后对照、112 项测试和 Clippy 通过，原生窗口及动态原片待验 | [视觉验收](Visual-Detail.md) |
| 专项三 | 运行时资源优化 | Windows OCR 工作进程减少大图副本，实测翻译队列和 60 秒空闲退出。整机常驻待验，Q01 仍失败 | [资源验收](Runtime-Resources.md) |

三个专项已按顺序执行完毕，到此停止。不发布。按用户决定，95% 和关键项 20/20 留作质量复测目标，不再冻结开发和 R3/R4。保留原始测量结果。此前单屏 DXGI 抓取和拓扑重新发现记录不代表完成物理多屏验收。
