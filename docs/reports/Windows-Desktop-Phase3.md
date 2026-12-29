# 阶段三 · Windows 桌面与 R3

2026-12-29，基于 7760708 及前两阶段未提交改动。Windows x64，0.1.0 Debug，单屏 3840×2160，150%，工作区 3840×2088。**三个入口均有实机取景证据，R3 部分验收，保留发布阻断。** 阶段三早段使用脱敏测试窗和系统输入操作普通客户端。用户更新偏好后停止桌面操作，后续只读系统计数器、运行测试和复核已有截图。下图均为本轮修复前的原像素裁剪，不能证明新构建的视觉表现。

## 入口和取景

| 操作 | 证据与结论 |
| --- | --- |
| I01–I03 | 悬停显示[五类总览](evidence/windows-desktop-20261229/before.png)，记录 7 秒、CPU 5%、GPU 46%。进入 [CPU 详情](evidence/windows-desktop-20261229/cpu.png)可见最近 60 秒和逻辑处理器第 1/7 页。文字、单位及操作区未见重叠。250/300/450 ms、返回取消收起、主动与被动 Esc 由回归验证，未测前台连续输入或逐帧时序。 |
| 灵动岛 | 在总览点击左下「截图」，得到[取景器](evidence/windows-desktop-20261229/island.png)。上方无灵动岛，拖选后显示[八控点](evidence/windows-desktop-20261229/edit.png)。 |
| 托盘 | 通过系统通知区定位浮豆，右键[菜单](evidence/windows-desktop-20261229/menu.png)点「取景截图」，出现[取景器](evidence/windows-desktop-20261229/tray.png)，Esc 后可打开 CPU 详情。预览底部出现 Windows 隐藏图标面板，证据已裁去该部分。需复核系统面板收起时序。 |
| 快捷键 | 沿用[阶段一 Alt+Shift+A 实测](Windows-Capture-Phase1.md)，未在新构建重复发送。两处点击各见一个取景界面，未统计底层窗口创建次数。 |
| I04 | 通知点击现在直接校验单调时钟截止时间。回归覆盖到期前点击、到期但定时器未运行、忽略提示、托盘找回和版本不符。真实点击及译文聚焦待验。 |
| I05–I07 | 六项设置、顺序和减少动效重载、热键冲突与单实例分支有测试。[只读拓扑探针](evidence/windows-desktop-20261229/native.log)连续 20 次一致，三种模式均解析到 (1575, 0)，690×138。未实测多屏、拔屏、全屏恢复、真实热键预占、改绑和重启。 |

阶段二[超时与重试](Windows-Translation-Phase2.md)未在这两次点击复现。代码复核发现 DXGI 只要收到鼠标元数据就会耗尽剩余等待预算。改为累计等待首个有效桌面呈现，超过 250 ms 后在等待超时时释放复制对象，沿用原时限走同输出 WGC。保留拒绝访问、会话、拓扑、时戳和保护标志限制。测试覆盖等待预算，尚无证据将两次历史超时唯一归因于此。重试已区分失败临时唤起和原本可见的主窗，命令受理后仅收起前者。普通截图和截图翻译的重试点击均有 Rune 回归。冷启动重复取景、主窗实际收起和隐藏确认耗时仍待测。

## 监控、曲线和无障碍

- M01–M06 的[原生读取](evidence/windows-desktop-20261229/native.log)报告 GPU 2、磁盘 5、网络 17 个计数器分组，不能据此推定物理设备数量。[五类实测](evidence/windows-desktop-20261229/live.log)均进入趋势和同次冻结导出数据。[90.64 秒测试](evidence/windows-desktop-20261229/long.log)在约 18 秒冻结，45 秒后暂停 8 秒，60 秒后将读取间隔从 1 秒改为 1.5 秒。结束时五类各 42 点，均小于 60 秒且跨暂停有缺口。另以未来时间验证历史清空。未修改系统时钟。
- GPU 详情新增独立共享显存，和专用显存分别显示，缺温度显示不可用。暂停时详情底部不再显示为实时值。八核定量、双卡、计数器重置和同号换盘为注入回归。真实显存总量和温度来源、跨盘卷、多设备切换、外接盘热插拔及所有详情页视觉仍待核对。
- S01–S02 实机勾选 CPU、内存、GPU，[02:13:24](evidence/windows-desktop-20261229/curves.png)和[02:13:40](evidence/windows-desktop-20261229/later.png)编辑器区域 1348×1017 的 RGB 逐像素相同。时间来自采集文件。取消三项后[仅保留画笔](evidence/windows-desktop-20261229/off.png)。预览曲线图例偏小，转视觉优化。选中设备、取消还原、无历史、时间窗和重复取景由回归覆盖。未做指定前后峰值、20 秒后真实导出及切设备和改译文联合实测。
- A01 补齐截图、翻译、曲线选中状态、设置、设备选择和逻辑处理器翻页的角色或标签。双倍缩放组件测试检查三个 GPU 字段中心在面板内，另有键盘框选、动效、对比度和播报策略测试。尚未验证系统高对比、200% 实际布局、读屏和全键盘翻译闭环。

## 截图遗留项

| 用例 | 本轮结果 |
| --- | --- |
| C01 | 系统鼠标依次拖动四角和四边，[结束画面](evidence/windows-desktop-20261229/handles.png)和[确认后尺寸](evidence/windows-desktop-20261229/tools.png)为 1540×509。未逐点记录每次位移，多屏边界、混合 DPI、旋转和热插拔待验。 |
| C02 | 画笔拖线后改回选择工具，[移动标注](evidence/windows-desktop-20261229/moved.png)再按 Delete，[标注数归零](evidence/windows-desktop-20261229/deleted.png)。输入法组字、长文、保存后继续编辑待验。 |
| C03 | 前阶段只读文件及错误路径证据保留。目录 ACL、剪贴板忙、磁盘满、权限弹窗、窗口创建失败尚未实测。 |
| C04 | [首次贴图失败](evidence/windows-desktop-20261229/sticker.png)保留版本 11，重试[贴图出现](evidence/windows-desktop-20261229/sticker2.png)。失败原因未确认。源测试框宽 1060 px，贴图内亮区约 1588 px，[滚轮后](evidence/windows-desktop-20261229/wheel.png)约 1444 px。[连续两次点击后](evidence/windows-desktop-20261229/reset.png)区域未变，窗口已移动，不能认定命中或复位。修正首次显示时物理像素到逻辑尺寸的换算，100/125/150/200% 单测通过。新构建首贴、双击命中、跨屏移动后重新适配仍待验。 |

## 验证与复现

- 运行 scripts/Test-Architecture.ps1 -Scope Full -Offline -Workers 4，两个入口链接，[生产检查](evidence/windows-desktop-20261229/production.log)26 项通过，工作区 364 通过、0 失败、13 默认忽略。[六包回归](evidence/windows-desktop-20261229/tests.log)303 通过、11 忽略，和工作区重叠。另运行[验证工程](evidence/windows-desktop-20261229/arch.log)17+3 通过。
- cargo clippy --offline -p fb-ui -p fb-win -p floatbean --all-targets -- -D warnings 首次报 copy_crop 参数过多，合并来源尺寸后[通过](evidence/windows-desktop-20261229/clippy2.log)。
- 四项非输入式 Windows 实测单独运行，命令如下。其余默认忽略项未因此签收。

~~~powershell
cargo test -p fb-win --offline --lib -- --ignored --nocapture native_counters_are_readable windows_reports_coherent
cargo test -p floatbean --offline --lib -- --ignored --nocapture live_counters_reach live_pause_keeps
~~~
