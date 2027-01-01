# ADR 0003 框选和首笔标注共用全屏画布

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

首次落笔会同时提交选区、切换坐标系、接收工作线程的预览并请求恢复桌面窗口。此前即使复用了底图，后台窗口抢焦点、控件重新挂载和新节点淡入仍会让画面闪一下。再次取景还可能短暂显示上一张截图。

## 决策

[取景控制器](../../crates/floatbean/src/capture.rs)提交选区后，编辑器继续占用同一个全屏覆盖层。标注以裁切区域的物理像素为准。以下四处共同维持画面连续性。

| 位置 | 切换时的处理 |
| --- | --- |
| [桌面窗口](../../crates/fb-ui/src/desktop.rs) | 只接受本次取景的恢复请求。编辑器可见时延后恢复主窗和贴图。若开启取景隐藏灵动岛，也延后恢复灵动岛。退出后重新检查锁屏和隐藏状态。 |
| [画布节点](../../crates/fb-ui/src/editor/view.rs) | 有冻结背景时，`editor-frozen-backdrop` 始终排在画布首位。四块遮罩、四条边框和工具栏保留稳定的键和槽位，避免首笔改变布局。 |
| [预览交接](../../crates/fb-ui/src/editor/preview.rs) | 按下、草稿转待提交标注和文字框切换用 `tx.instant()`，避免从透明开始淡入。会话、框选状态、画布尺寸或裁切原点变化时用 `tx.settle()` 结束原坐标系的动画。 |
| [图像与显示器](../../crates/fb-ui/src/editor.rs) | 同一会话内的同尺寸编辑预览通过 `Pixels::set_shared` 原位换图。只有目标屏变化才重新调用 `set_display`。[全屏覆盖层](../../crates/fb-ui/src/desktop/tray.rs)启用 `release_gpu_when_hidden()`，避免再次显示旧帧。 |

进入编辑态时，`mask_backdrop_crop` 将背景里的选区填成不透明黑色。擦除提交后移除冻结背景。像素复用条件和清零顺序见 [ADR 0006](0006-redaction.md)。

## 输入与输出

- 编辑器从 `EditorSession::preview_background` 接收已遮挡的底图和附加面板。Rune 先画原位译文，再恢复擦除区的遮挡像素，最后绘制手动标注。拖动时只更新标注几何，改字时由输入框接替原文字。导出由 `Composite` 按同样顺序展平。文字框使用 Rune 的字体测量和换行规则，预览与提交共用同一个物理像素矩形。
- [标注样式](../../crates/fb-core/src/annotation.rs)定义八种颜色、三档粗细。预览和[导出绘制](../../crates/fb-image/src/compose/render.rs)都从 `AnnotationThickness::metrics(scale_percent)` 读取尺寸，避免换 DPI 后线宽或箭头大小不一致。
- 点空白处结束文字草稿时，按下事件设置 `dismissed_draft_on_down`。抬起或取消时清除标记，避免同一次点击又新建空文本框。
- [贴图](../../crates/fb-ui/src/sticker.rs)同时支持拖动和双击还原。用 `.on_drag` 检查位移长度，达到 3 pt 后调用 `tx.drag_window()`，避免与双击处理冲突。
- [截图翻译](../../crates/floatbean/src/lib.rs)通过 `OcrLayout` 取得行包围盒，按裁切区坐标原位绘制译文。[文字卡片](../../crates/fb-ui/src/editor/language_card.rs)的滚动状态各分量变化均小于 0.25 时调用 `tx.live_only()`，避免重复重建视图。

## 影响与验证

隐藏时释放图形资源，下一次取景需要重新建立资源。[编辑器测试](../../crates/fb-ui/tests/editor.rs)覆盖首笔、原位译文和文字框。[窗口恢复测试](../../crates/fb-ui/src/desktop/tests.rs)覆盖提交选区后主窗和灵动岛仍隐藏的时序。

实机连续截取两幅明显不同的测试图。逐帧检查首笔是否闪白、边框是否跳动、第二次是否出现前一幅图。按[回归矩阵](../development/regression-matrix.csv)的 C01、C02、C04 和 L03 复核导出与贴图。
