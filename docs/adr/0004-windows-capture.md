# ADR 0004 隐藏确认后按显示器采集桌面帧

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

窗口隐藏回执只能说明窗口已隐藏，桌面合成器可能尚未完成合成。静止桌面又可能一直没有新的呈现时间戳。另一方面，HDR 桌面的线性亮度可能超过 1，过早转换到 8 位会丢失亮部细节。

## 决策

### 先确认隐藏，再选择帧源

1. [取景事务](../../crates/fb-image/src/capture.rs)关联本次 `CaptureId`、触发时刻、性能快照和显示拓扑。逐个确认待隐藏窗口。灵动岛已隐藏时，[hide_confirmed](../../crates/fb-ui/src/island.rs)直接回执。未确认隐藏时取消取景。
2. [Windows 抓屏实现](../../crates/fb-win/src/capture/native.rs)核对目标屏和旋转，执行 `DwmFlush()` 后新建 DXGI 桌面复制对象。丢弃仅含光标更新或早于触发的帧。每次取到帧都要配对释放。
3. 允许回退时，`first_present_wait` 为 DXGI 首次有效呈现累计分配 35 ms。超时后释放复制对象，在同一输出上新建 Windows Graphics Capture（WGC）会话。创建复制对象失败时，除拒绝访问外也可直接尝试 WGC。两条路径共享本次取帧的 1 秒截止时间。
4. 遇到拒绝访问就停止。DXGI 一旦报告 `ProtectedContentMaskedOut`，本次不再切换帧源。合格帧保留系统遮蔽。会话失效、目标尺寸或拓扑改变时丢弃结果，重新取景。

静止桌面有一个例外。新建的 WGC 会话可能只给出一张时间戳早于触发时刻的快照。完成隐藏确认、合成同步、交互会话和尺寸校验后，`monitor_frame` 接受这张快照。此例外不适用于 DXGI 旧帧，也不允许沿用上一次取景缓存。

[架构第 11 章](../architecture/FloatBean-Architecture.md#11-取景时序与隐藏确认)规定的 35 ms 用于决定何时回退到 WGC。第 17 章的 P95 ≤ 250 ms 衡量从接受快捷键到可框选的总耗时。

### 按实际纹理格式转换颜色

每次取景通过 `IDXGIOutput6::GetDesc1` 和 `QueryDisplayConfig` 查询输出色彩状态。HDR 下优先用 `DuplicateOutput1` 或 WGC 请求 `R16G16B16A16_FLOAT`。设备只给出 BGRA8 时按实际格式处理，无法还原此前已裁白的像素。

FP16 路径按 `SDRWhiteLevel / 1000` 得到白电平比例。读数为 3000 时，scRGB 线性值 3.0 对应 SDR 白。先除以 3.0，再按 sRGB 传递函数量化为 8 位。按白电平缓存 64 KiB 查找表，未旋转的大图用 `std::thread::scope` 按行并行转换。

读取纹理时跳过行尾填充，输出紧密排列的 RGBA8。DXGI 按屏幕方向校正旋转，WGC 已返回桌面方向。裁切限定在起始屏内，避免重复旋转或缩放。

## 影响与验证

静态快照的时效依赖本次新建的捕获会话。色彩归一化保留 SDR 界面层次，导出仍为 SDR 图像。

[取景测试](../../crates/fb-image/tests/capture.rs)覆盖隐藏失败、负坐标、超时和拓扑变化。`native.rs` 中的 `cursor_updates_do_not_consume_the_fallback_budget` 检查首帧等待预算，`scrgb_f16` 相关测试覆盖白电平、灰阶、行跨度及旋转。按[实机清单](windows-retests.md)分别复核静止桌面、HDR 色卡和多屏取景。

复测 UU 远程场景时，在同一显示器和缩放设置下，分别对比未运行、运行但未连接、远程连接中三种状态。记录是否进入框选、是否能提交选区，以及失败阶段和错误码，区分取帧失败与进入编辑态后的显示问题。
