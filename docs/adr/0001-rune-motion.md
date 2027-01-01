# ADR 0001 用 Rune 驱动界面动效

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

灵动岛同时接收悬停、设备采样和翻译进度。旧实现每隔 16 ms 唤醒 UI 线程计算位置。定时器与显示器刷新不同步，展开中途移出指针还会丢失运动速度。采样刷新也可能让正在展开的胶囊直接跳到终点。

## 决策

[交互状态机](../../crates/fb-ui/src/island_motion.rs)决定何时切换形态。[RuneIslandSurface::tick](../../crates/fb-ui/src/island.rs)只为离散事件安排下一次唤醒。默认悬停 100 ms 后展开，离开 150 ms 后收起。等待时间和动画时长分别计算。

在当前固定版本的 Rune 中，缺少输入事件且未指定动效的 `OverlayHandle::update` 会按 `Commit::Unprompted` 即时更新。这适合读数刷新，形态切换则需要显式启用动画。

| 触发条件 | Rune 如何更新 |
| --- | --- |
| 形态切换 | 在 `OverlayHandle::update` 内显式调用一次 `tx.animated()`。由 Rune 按垂直同步推进，中途反向时保留速度。 |
| 展开与收起 | 展开用 `SPRING_EXPAND`，参数为 `Spring::new(0.28, 0.22)`。收起用 `SPRING_COLLAPSE`，参数为 `Spring::new(0.22, 0.0)`，避免回弹。 |
| 指标刷新 | 仅更新读数。形态未变时不重启动画，不为每帧提交视图。 |
| 翻译进行中 | [进度环](../../crates/fb-ui/src/island_visual.rs)用 `LoopSpec::rotation` 连续旋转。 |
| 减少动态效果 | 系统或用户任一设置开启时，跳过几何插值和悬停时的轻微放大，保留短淡入淡出。 |

所有面向用户的窗口、确认框和提示都在 `fb-ui` 内用 Rune 绘制。操作界面使用[深色 HUD](../../crates/fb-ui/src/theme.rs)，阅读和输入界面使用同一文件的浅色卡片样式。平台层只返回状态和错误，不弹出 `MessageBoxW`。

[设置控件](../../crates/fb-ui/src/preferences.rs)给开关滑块等活动子节点分配稳定的 `key`，让 Rune 在两次布局之间识别同一元素。[下拉菜单](../../crates/fb-ui/src/preferences/select.rs)通过 `anchored_fit` 对齐触发器，用 `anchored_backdrop` 接收外部点击，打开时不挤动设置预览。

## 影响与验证

应用只控制起点、目标和事件时机。升级 Rune 时要复核默认提交方式、节点身份和运动轨迹。只检查动画终点会漏掉中途跳帧。

[动效测试](../../crates/fb-ui/src/island_motion.rs)按 120 Hz 步进，检查展开时的回弹范围、折返速度、指标刷新以及动画期间的视图提交次数。[设置测试](../../crates/fb-ui/src/preferences/tests.rs)覆盖菜单展开、外部点击和减少动效。实机按[回归矩阵](../development/regression-matrix.csv)的 I01 至 I05、A01 复核焦点和动效。
