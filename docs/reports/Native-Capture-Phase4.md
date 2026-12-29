# 阶段四 · macOS 与 Linux 原生截图

**部分验收。** Windows x64 主机，Rust 1.99.1。WSL Ubuntu 26.04 的 Xvfb 隔离屏幕通过取帧、框选及 PNG 导出。未操作用户桌面。Mac 与真实 Wayland 会话未签收。[测试摘要](evidence/native-phase4/checks.log)

| 路径 | 已验证 | 仍需实机验证 |
| --- | --- | --- |
| X11 | GTK 受控窗口，GDK 3 读取指针所在屏，640×360 首尾像素断言，框选前拒绝编码，向内裁 16 px 后得到 608×328 PNG，取消后释放会话 | 物理多屏、缩放、热插拔、桌面入口与窗口隐藏 |
| Wayland | Rust 路由测试覆盖 XWayland 共存时优先 Portal，子进程模拟取消、超时；检查本机 Gio 调用签名 | WSL 缺 Gst typelib 和可验收的桌面共享会话。未跑真实 Portal 选择、PipeWire 传帧、撤权、关闭及重试 |
| macOS | aarch64-apple-darwin Rust 交叉检查通过 | 无 Apple SDK。Swift 未编译、未签名，首授、拒绝、撤权、Retina、旋转、画面方向和菜单栏待验 |

![Xvfb 隔离屏幕裁切实测](evidence/native-phase4/x11.png)

目视核对上半部深蓝、下半部绿色，文字正向、完整。仅保存测试卡裁切图。首次导出证据时 Cargo 测试工作目录与调用目录不同，导致相对路径写入失败。改为传入绝对路径后两次运行通过。

## 实现和依赖

- [运行时](../../crates/floatbean/src/lib.rs)在生产启动时选用原生后端。[协调器](../../crates/fb-image/src/capture.rs)允许系统选屏后才确定物理尺寸。授权最多等 60 秒，确认窗口隐藏后才发取帧指令，沿用一秒取帧及错误恢复规则。单次读取上限 33,554,432 像素（128 MiB RGBA）。本阶段按单输出局部坐标处理，未追踪冻结后的拓扑变更。
- [Linux 助手](../../crates/fb-win/src/capture_linux.py)由 Rust 内嵌，依赖 /usr/bin/python3、PyGObject。X11 需要 GDK 3 和 GdkPixbuf。Wayland 需要 Gio、xdg-desktop-portal 和支持 ScreenCast 的桌面后端、PipeWire、GStreamer 1.0 的 GI 绑定及 pipewiresrc、videoconvert、appsink。仅请求一个显示器，通过授权 FD 取帧。缺组件、拒绝或异常时不退回 X11 或测试图。当前只接受紧密排列的 PipeWire RGBA。
- [Swift 助手](../../crates/fb-win/src/capture_macos.swift)采用 macOS 14+ ScreenCaptureKit。在 Mac 运行 cargo build -p floatbean --release 时，[构建脚本](../../crates/floatbean/build.rs)用 Xcode 编译同目录 floatbean-sck。分发时须一起打包、签名并核对系统屏幕录制权限归属。跨平台 cargo check 跳过 Swift。
- [进程协议](../../crates/fb-win/src/unix_capture.rs)使用匿名管道，助手返回就绪或取消，收到取帧命令后传小端宽高及 RGBA，退出时回收子进程。未新增生产截图落盘。未覆盖非 Windows 剪贴板和贴图。

## 复测

Windows 分别对 aarch64-apple-darwin、x86_64-unknown-linux-gnu 运行 cargo check -p floatbean --target 目标。两者均通过，保留 selection.rs 和 monitor.rs 的非 Windows 未使用项警告。以下前两条在 Windows 通过 78 项、忽略 7 项，在 WSL 离线通过 57 项，另有一项用第三条单独执行通过。WSL 首次缺锁定的 Rune 修订，复用本机 Cargo Git 缓存解决。

```sh
cargo test -p fb-win -p fb-image -p floatbean --lib
cargo test -p fb-image --test capture
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 xvfb-run -a -s "-screen 0 640x360x24" python3 scripts/verification/x11_fixture.py docs/reports/evidence/native-phase4/x11.png
```

第三条仅在隔离 Xvfb 环境执行，另需 GTK 3、xauth 及已缓存的 Cargo 依赖。真实设备复验时使用脱敏测试卡，先取消再重试，验证拒绝后没有成功帧，授权后浮豆窗口不入镜，确认框选与导出像素一致，并检查退出后无共享指示及残留助手。
