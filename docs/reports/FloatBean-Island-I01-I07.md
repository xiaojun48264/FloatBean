# 灵动岛修复与验收记录

后续[动效和启动专项验收](FloatBean-Island-Visual.md)记录了原位展开、收起、卡片悬停、标签过渡和 Windows 图标的修复。下文保留前一轮实测数据。新实现固定原生窗口外框，动效尺寸以可见轮廓为准。

**本轮结论**　Windows 工作区构建通过，338 项测试和 [26 项架构检查](island/architecture.txt)通过。在一台 150% 缩放、工作区 3840 × 2088 的 Windows 设备上完成了两组跨进程实测。原生输入、设置重启和快捷键均取得实测证据。多屏热插拔和真实翻译任务仍不能签署验收。

依据为[产品第 03、04、18 节](../FloatBean.md)、[架构第 06、07 节](../architecture/FloatBean-Architecture.md)和[差距审查](../reviews/FloatBean-Implementation-Gaps-326f427.md)。界面对照[原始设计稿第 2、3 页](../reference/浮豆FloatBean-产品定位.pdf)和[交互动效原片](../reference/浮豆FloatBean-灵动岛动效.mp4)。

## I01–I07 逐项证据

### 实机验证边界

[焦点和全屏记录](island/hover-live.txt)与[改绑、任务及重启记录](island/settings-live.txt)为修复过程中的分组记录。[验证宿主](../../scripts/verification/island_live.rs)复用生产桌面事件循环、Rune 窗口、托盘、快捷键注册器和设置存储，使用隔离实例名和临时用户目录。[外部输入进程](../../scripts/verification/island_input.py)创建原生 Edit 窗口并通过 Windows SendInput 驱动，采集窗口尺寸、实际前台归属和输入结果。托盘通过本次测试宿主的图标回调唤起实际 Windows 菜单。验证未读取日常编辑器内容、桌面图像、用户配置或剪贴板。

[相关自动化测试](island/tests.txt)摘自工作区日志。下表的图片来自 Rune 离屏渲染，固定读数用于复核布局。实际监控读取系统计数器，缺失的硬件数据标为不可用。

| 用例 | 修复和已验证行为 | 仍待实机检查 |
| --- | --- | --- |
| I01 常驻 | [常驻胶囊](island/render-compact.png)实测位于 (1747, 20)，尺寸 345 × 56 物理像素。跨进程输入 17 个字符，指针停留 252 ms，全部收到，未展开且前台未变。另测 [100% 宽读数](island/render-maximum.png)。 | 手工中文输入法组字和候选框操作。 |
| I02 展开与收起 | 悬停后第 327 ms 开始变化，第 605 ms 达到 [总览](island/render-overview.png) 738 × 446。移出 200 ms 返回，保持展开。再次离开后第 476 ms 开始收起，第 697 ms 回到常驻。已覆盖 [CPU](island/render-cpu.png)、[内存](island/render-memory.png)、[GPU](island/render-gpu.png)、[设备](island/render-devices.png)、[磁盘](island/render-disk.png) 和 [网络](island/render-network.png)。 | 其他刷新率和 DPI 下的原生交互。 |
| I03 焦点与 Esc | 纯悬停时外部 Edit 收到 Esc。热键打开时 Esc 收起并归还焦点。动画中快速 Esc 也能收起，下一次 Esc 由外部 Edit 收到。托盘与新热键打开编辑器后 Esc 均能回到原窗口。菜单、详情、草稿与输入框用 Rune 分层路由测试。 | 编辑器使用测试图。未实测第三方输入法或跨虚拟桌面切换。 |
| I04 活动 | [进度环](island/render-progress.png)与主胶囊的间隙实测可以穿透。点击 [完成提示](island/render-completed.png) 和忽略后从托盘打开两条路径都已实测。提示恢复常驻约 2069 ms。关闭提醒、拒绝旧版本、按截图归属找回另有回归测试。 | 测试宿主返回固定译文。[L01 两向质量仍未达标](FloatBean-Offline-Translation.md)，生产总览继续显示「截图提取文字」。[双按钮原稿场景](island/render-reference.png)仅用于对照。 |
| I05 设置 | 从原生总览点击齿轮，在[六项设置](island/settings-default.png)中选磁盘、内存并开启减少动态效果。[预览](island/settings-custom.png)复用胶囊。退出后重启测试宿主，读回两项顺序及动效，展开只测到两档尺寸。另有[小窗口](island/settings-small.png)、[高缩放](island/settings-2x.png)样本。 | 使用隔离设置文件，不更改用户实际偏好。 |
| I06 显示器 | 单屏真实枚举覆盖三模式。实测独立无边框全屏窗口触发隐藏，热键临时唤起，Esc 后再隐藏。全屏中从托盘手动隐藏，退出全屏后保持隐藏，再从托盘恢复。模拟双屏覆盖跨屏返回、负坐标、缩放变化、拔屏及延迟恢复。 | 本机只有一个可用屏幕。跨屏移动、拔插线缆、独占全屏仍需实机复核。 |
| I07 快捷键 | 外部进程预占临时组合，启动报告[冲突](island/settings-conflict.png)。从托盘打开截图编辑器，在[设置页](island/settings-keyboard.png)改绑。连续四次按下、一次抬起只派发一次截图，重启后新键可用。第二次启动转发给原宿主。另测[内部重复](island/settings-duplicate.png)、[Esc 撤回草稿](island/settings-escape.png)和存储失败回滚。 | 使用临时 Ctrl+Alt+数字，截图工作线程用固定图像替代。未占用用户的默认热键，未执行真实取景。 |

## 原片与窗口时序

原片索引为 0.0 秒常驻、3.0 秒总览、5.3 秒 GPU、7.6 秒磁盘、10.3 秒收起、13.0 秒进度环、14.7 秒完成、16.4 秒复位。位置以顶部中央为锚点，距顶边 13 个逻辑像素。胶囊为 230 × 37，总览为 492 × 297。原片按 200% 比较，测得展开宽度约 460 → 476 → 996 → 984，收起约 984 → 446–448 → 460。测试按指定时刻核对回弹宽度，容差 3 个原片像素。

| Windows 原生探针 | 悬停后首个变化 | 总览稳定并触发移出 | 首个收起变化 | 回到常驻 |
| --- | ---: | ---: | ---: | ---: |
| [普通动效](island/normal.txt) | 317 ms | 612 ms | 1081 ms | 1319 ms |
| [减少动态效果](island/reduced.txt) | 317 ms | 439 ms | 906 ms | 1018 ms |

时间从首次呈现确认后发送悬停开始计算，包含等待下一帧的开销。普通模式的最大、最小回弹宽度为 498.1 和 223.9 个逻辑像素。减少动态效果只有两档尺寸。日志记录窗口控制器提交的几何和透明度，未测量显示器实际扫描输出。两次均在真实窗口上读回 `WS_EX_NOACTIVATE`，并收到原生隐藏确认。

**复测范围**　上方分组实测完成后又补了短按防激活、悬停到期复核和进度环左移。最后两次窗口探针覆盖了新样式和动画。交互测试在桌面持续有输入时自动停止，短按 250 ms 提前松开和长按 400 ms 主动打开尚未完成最终跨进程复测。

### 实测发现与修复

- 主动打开后收起曾把焦点留在胶囊。Rune 锁定版本的 Windows 分支只处理主动请求，见本地依赖 `rune-host/src/overlay/input/mod.rs` 第 742–748 行。现由 [Windows 焦点适配器](../../crates/fb-win/src/foreground.rs)一次性记录外部窗口标识、进程和线程，归还时再次核对前台、可见性、最小化状态和进程归属。若用户已切走则放弃归还。锁屏清空记录。
- 托盘菜单会先激活隐藏菜单窗口。现于菜单打开之前记录外部目标，区分工具浮层与普通设置窗口。未注册全局 Esc 或安装键盘钩子。
- 仅长按模式下，提前松开曾保持胶囊键盘焦点。保留单个 Rune `OnDemand` 窗口，呈现后只给当前 UI 线程的岛窗口加 `WS_EX_NOACTIVATE`，主动打开时显式请求键盘。与架构表被动 `KeyPolicy::None` 的实现方式不同。到达悬停阈值时还会复核显示器和实际命中窗口，防止延迟的移出消息导致误展开。
- 取消或失败的改绑不覆盖正在工作的组合。快捷键草稿按 Esc 放弃本次编辑，失焦不自动提交。全屏判定改用客户区两个角的物理坐标，枚举前后拓扑不一致时放弃旧结果。
- 对照视频调整豆形标志与读数基线、[进度过渡](island/render-progress-mid.png)、完成箭头和详情信息位置。主胶囊让位时保持原宽，额外透明边距将原片比例下的左移量从 43 px 调至 46 px。系统字体和实时曲线仍会与演示帧不同。
- 原生调试验证使用 16 MiB 栈预留，已检查桌面 MSVC 构建产物的 PE 头。设置背景取自动效原片。

## 复测

在 Windows x64 仓库根目录执行。离线复测需要既有依赖缓存。热键测试会短暂注册空闲的 Ctrl+Alt+Shift+数字组合并在退出时释放。原生探针会在主显示器短暂显示两次胶囊，不读取桌面图像、用户设置或剪贴板。

```powershell
cargo build --workspace --locked --offline
$env:FLOATBEAN_TEST_NATIVE_HOTKEYS = '1'
cargo test --workspace --locked --offline -- --include-ignored
pwsh -NoProfile -File scripts/Test-Architecture.ps1 -Scope Full -Offline
pwsh -NoProfile -File scripts/Test-IslandWindow.ps1 -Offline
cargo run --offline --locked -p fb-ui --example island_preview -- --snap artifacts/overview.png --scene overview
```

交互测试另需 64 位 Python 3 和解锁的 Windows 桌面。会短暂显示窗口和无边框全屏，移动指针并发送测试按键。请在测试期间保持输入空闲。脚本只操作自己创建的窗口，退出时释放临时组合。检测到其他前台窗口或指针被接管即中止。下列两次运行分别覆盖长按与完整流程。

```powershell
pwsh -NoProfile -File scripts/Test-IslandLive.ps1 -Offline -RunInteractive -LongPressOnly
pwsh -NoProfile -File scripts/Test-IslandLive.ps1 -Offline -RunInteractive
```

[界面示例](../../crates/fb-ui/examples/island_preview.rs)支持常驻、总览、详情、活动和边界值。桌面入口为 `target/debug/floatbean.exe`，需与同次构建的 `fb-language.exe` 和 `fb_win.dll` 放在同一目录。
