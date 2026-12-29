# Windows 截图链路实机验收 · 2026-12-29

后续进展见[阶段三复核](Windows-Desktop-Phase3.md)。下文保留本阶段当时的验收状态。

**单屏主流程通过，C01–C04 部分验收，P0-06 保留。** 基于 7760708，Windows x64，GTX 1650 SUPER，单输出 3840×2160，150%，0°。使用本地 Debug 客户端。未验证 Release 和物理双屏。下方链接均为脱敏色卡及本地测试结果。

## 入口与首帧

| 入口 | 实际操作和结果 | 证据边界 |
| --- | --- | --- |
| Alt+Shift+A | Windows 全局键原先出现[超时提示](evidence/windows-capture-20261229/timeout.jpg)。修复后在移除测试入口的普通构建上再次发送，出现一个 [3840×2160 取景界面](evidence/windows-capture-20261229/hotkey.jpg) | 实际系统按键。另在带观测的客户端复测并导出贴图 |
| 灵动岛 | 从[桌面胶囊](evidence/windows-capture-20261229/island.jpg)对应的 monitor_event(Capture(false)) 触发，冷启动首次取景成功。[蓝框与八控点](evidence/windows-capture-20261229/grips.jpg)可见，Enter 确认 1140×450 | 自动化工具未列出 Rune 浮窗。使用临时进程内测试入口调用实际事件处理，未验收鼠标点击命中 |
| 托盘 | 调用菜单使用的 enqueue_tray_action，Esc 取消后再进入取景，完成[编辑及保存](evidence/windows-capture-20261229/editor.jpg) | 验证菜单命令之后的路径，未实际展开通知区域菜单 |

复现时在受控色卡上触发取景，选物理矩形 (250,350) 至 (1390,800)，确认后绘制箭头、中文“浮豆截图验收”和黑色遮挡，撤销、重做，先触发写入错误，再换路径保存并复制。再取相同区域做同样编辑后贴图。除真实热键外，Esc、Enter、框选、标注和提交通过客户端键处理、选区及命令队列触发。窗口、抓屏、合成、剪贴板和文件写入均为实机路径。临时入口已移除。[事件记录](evidence/windows-capture-20261229/events.log)按运行先后追加，版本号每次启动重置。safe 仅表示测试色卡抽样匹配，早期使用固定色值，之后改用通道顺序判断。

## 发现与修复

1. [旧隐藏日志](evidence/windows-capture-20261229/trace-before.log)中，未显示的编辑器和空贴图槽分别等待约 896 和 982 毫秒。现在跳过未显示或已确认隐藏的对象，关闭中的对象仍等原生回执。优化未旋转画面的逐行 BGRA 转换，保留旋转和行间填充处理。
2. [初始 DXGI 色卡](evidence/windows-capture-20261229/chart.log)三帧成功，随后客户端和独立探针均出现无首帧超时。DuplicateOutput1、唤醒测试及动态色卡未消除问题。仅在成功创建桌面复制对象且首次等待 250 毫秒未收到任何帧时，释放复制对象，使用同一设备及显示器创建 Windows Graphics Capture 会话。250 毫秒是本轮选取的等待预算，给合成和回读留出余量。仍检查会话、时间戳、尺寸、拓扑及总时限。最初逐帧关闭 WinRT 环境曾导致第二帧访问冲突，改由 windows-core 激活工厂管理后连续通过。[流程日志](evidence/windows-capture-20261229/flow.log)及[上限复测](evidence/windows-capture-20261229/trace.log)合计 15 次均走此路径，灵动岛位置 y=32 的抽样行均与背景一致。该结果不代表原生 DXGI 超时原因已消除。
3. DXGI 返回正常纹理且带系统遮蔽标记时保留系统像素并提示遮蔽。访问拒绝、已丢失访问权或拓扑变化仍停止。标记与拒绝仅有回归测试，本次没有真实受保护窗口或权限拒绝样本。
4. 旧箭头尖仅约 3 像素，缩小后难辨。改为三像素红色线条和随方向及长度变化的箭头尖。补齐蓝色选区边框。首轮测试框少遮两位示例数字，复测扩大测试范围，核对[最终 PNG](evidence/windows-capture-20261229/saved.png)。
5. [旧贴图挡住上限选择](evidence/windows-capture-20261229/overlap.jpg)。现在延迟至编辑结束恢复，锁屏取消恢复。[复测选择行](evidence/windows-capture-20261229/limit.jpg)全部可见。一次抓到[色卡刷新中间画面](evidence/windows-capture-20261229/redraw.jpg)，抽样未通过，未提交，取消后重取成功。

## C01–C04

| 用例 | 已核对 | 待验 |
| --- | --- | --- |
| C01 | [4K 连续三次](evidence/windows-capture-20261229/runtime.log)取景 350、363、338 毫秒，计至运行时返回，不含窗口绘制。蓝框八控点目视通过，Rune 回归逐一向外拖动并复位。[拓扑失效](evidence/windows-capture-20261229/topology.log)注入过期数量后重新发现真实显示器并取帧 | 左侧 150% 副屏与 100% 主屏、跨屏边界、旋转、实际拔插、物理鼠标逐点拖动 |
| C02 | 第 10 版编辑预览、保存 PNG、注册 PNG 格式读回及 CF_DIB 还原后 513,000 像素一致。另一会话第 7 版[贴图窗口](evidence/windows-capture-20261229/sticker-window.jpg)导出与其预览一致，两次输出[差异为零](evidence/windows-capture-20261229/compare.log)。保存与复制同版，复制和贴图各自会结束编辑 | 中文输入法组字、长文、画笔及标注移动删除的实机交互。贴图与复制未在同一编辑会话连续提交 |
| C03 | [剪贴板原文和序列号](evidence/windows-capture-20261229/cancel.log)经三轮取景、框选、编码、取消未变。客户端以普通文件作父路径触发失败，保留编辑后换路径成功。[真实只读文件测试](evidence/windows-capture-20261229/readonly.log)验证同版本重试、原件及临时文件清理 | 只读目录 ACL、剪贴板忙、磁盘满、真实权限弹窗和取景窗口创建失败 |
| C04 | 创建五张，尝试第六张出现 1–5 选择，关闭 1 后成功创建 6，总数仍为五。缩放复位有组件测试 | 实际滚轮及双击操作、跨屏移动、混合 DPI 原尺寸 |

## 验证记录

- cargo build --locked --offline -p floatbean 成功。普通客户端使用 target/debug/floatbean.exe。
- scripts/Test-Architecture.ps1 -Scope Full -Offline 通过，日志合计 357 项通过、11 项默认忽略。四包回归 225 项通过、10 项默认忽略，含托盘图标测试。两组计数重叠。交互测试另行运行，见上方日志。
- Clippy 四包检查完成，copy_crop 参数数目仍有一项警告。工作区另有 fb-language 既有编译警告。
- 完整构建、回归、原始剪贴板、预览及贴图副本保留在本机 artifacts/phase1。旧 artifacts/dxgi-live 保留。未推送。
