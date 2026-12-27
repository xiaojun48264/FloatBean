# 悬浮岛动效与 Windows 启动验收

本次复核[第 03 节和动效附录](../FloatBean.md)及[原片](../reference/浮豆FloatBean-灵动岛动效.mp4)。[上轮 I01–I07 记录](FloatBean-Island-I01-I07.md)中窗口外框尺寸的采样方法只适用于旧版本。

## 原位展开和收起

实测环境为 Windows、144 DPI（150%）、GTX 1650 SUPER、Rune DX12。验证宿主直接编译生产窗口和动效代码。它在主屏顶部创建原生悬浮窗口，使用固定读数，向自身的 Rune 组件发送指针事件。录制脚本在独立灰色底板上截取 DWM 合成后的窗口区域，跳过有其他窗口遮挡的样本。仅使用胶囊和面板的黑色轮廓测量位置。帧号从 0 开始，时间采用采集时钟。

![上排为旧版，下排为修复后。依次为展开中、详情收起前段和后段](island/visual/windows-motion.png)

上排第 35 帧向左偏移 142.5 个物理像素，第 297、300 帧可见右侧和底部直切。旧实现同步修改窗口大小、位置和内容，实际呈现时三者进度不一。现在原生窗口保持 502 × 306 逻辑像素，内部以顶部中心为缩放原点。轮廓和内容使用同一帧，收起时整张面板随可用高度缩小并淡出。透明留白不拦截点击。


## 悬停与标签切换

![实机录制。第一行是 CPU、GPU 悬停和进入详情，第二行起展示 GPU 切换至磁盘的滑块与读数](island/visual/windows-states.png)

[原尺寸三列对照图](island/visual/compare-before-film-after.png)从左到右依次为修改前离屏渲染、原片、修改后离屏渲染。以下测量统一采用原片 2 倍基准，横坐标相对于对齐后的裁幅。

- [悬停采样](island/visual/card-hover.csv)显示 GPU 底色从 412 像素宽的灰色变成 452 像素宽的蓝色，采样点与原片同为 RGB(20, 25, 36)。进入 500 毫秒后渐亮，离开时淡出。原片只完整展示 GPU 悬停，CPU 按相同范围和时序使用绿色底色。
- 总览向左退，详情从右侧进入。原片中途的蓝色卡片背景更快消失，Rune 的离场快照仍保留少量蓝色，滑入结束后消失。
- [标签滑块采样](island/visual/tab-centers.csv)显示 GPU 到磁盘的五个关键帧中心误差不超过 0.5 像素。悬停不切换，点击后同一个滑块移动、轻微越过目标并回弹。设备名、图表和读数分段淡出淡入，避免两组内容叠加。

## 启动和回归

Windows MSVC 主程序使用 GUI 子系统。检查 Debug 和 Release 的资源组，10 档图标逐字节匹配项目 ICO，全部通过 Windows 图标加载。可查看[从 Release 提取的 256 像素图标](island/visual/icon-256.png)。托盘取同文件的多尺寸彩色图标。

在临时设置目录中直接启动两版主程序，没有给进程传入隐藏窗口参数。托盘和悬浮窗均已出现，前台未被抢占。观察进程分别进行了 5 次控制台附着检查，均返回 [ERROR_INVALID_HANDLE](https://learn.microsoft.com/en-us/windows/console/attachconsole)。用 WM_NCHITTEST 核对胶囊中心可命中、两侧留白和下方区域可穿透。观察结束后回收测试子进程。见[启动和资源记录](island/visual/startup.json)。

工作区 344 项测试、26 项架构检查以及格式检查通过。另测普通和减少动效模式，均完成展示、收起和隐藏。保留离线翻译质量门槛。此次动效录制没有移动系统鼠标，没有重测物理多屏拔插。

## 重录

在 Windows 上使用 PowerShell 7、Python 3 和提供 libx264 的 FFmpeg。每次使用新目录。

```powershell
$probe = ./scripts/Test-IslandWindow.ps1 -Offline -Release -BuildOnly
$dest = Join-Path $PWD "artifacts/island-tour-$([guid]::NewGuid())"
python scripts/verification/island_frames.py "$probe/island_window.exe" (Get-Command ffmpeg).Source $dest
```

[采集脚本](../../scripts/verification/island_frames.py)生成按采集时间回放的 replay.mp4、保留所有采样帧的 frames.mp4、对应的帧表及[窗口事件日志](island/visual/tour.txt)。旧版复现和修复版录制的动作停留时长不同，比较时按动作起点、相近轮廓宽度对齐。

## 验收边界

本轮在一台 150% 缩放的 Windows 设备上完成了真实 DWM 窗口、命中测试、前台归属、冷启动和图标资源验收。测试宿主通过 Rune 自身的指针注入驱动 CPU、GPU、磁盘和 Tab 操作，未移动系统鼠标。多屏拔插、全屏切换和真实翻译任务沿用上一轮隔离宿主的记录，没有在本轮重新拔插物理显示器。

