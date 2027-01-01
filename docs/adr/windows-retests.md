# Windows 实机复测清单

本清单配合 [ADR 0009](0009-verification.md) 使用。基线 `7fd8915` 在 Windows 下有 22 个带 `#[ignore]` 的测试。先在仓库根目录列出当前版本的测试。下列命令只列名称，不执行实机操作。

```powershell
cargo test --workspace --locked -- --ignored --list
```

按需选择单项。下面两条命令分别展示库测试和集成测试的运行方式。先确认桌面已解锁且只显示虚构数据。第二条会显示临时色卡并采集屏幕像素。

```powershell
cargo test -p fb-win --lib --locked windows_reports_coherent_live_work_areas_and_restores_thread_dpi -- --ignored --nocapture
cargo test -p fb-win --test live_dxgi --locked desktop_duplication_live -- --ignored --exact --nocapture
```

以下用函数短名定位测试。库测试的全名包含模块路径，按短名筛选时不加 `--exact`。运行后确认匹配到目标测试，并核对实际产生的证据。不要在日常桌面一次运行全部忽略项。

## 显示器、取景与输入

| Cargo 目标 | 测试 | 前置条件与观察点 |
| --- | --- | --- |
| [fb-win 库](../../crates/fb-win/src/island.rs) | `windows_reports_coherent_live_work_areas_and_restores_thread_dpi` | 交互式桌面。核对工作区和调用前后的线程 DPI 上下文。 |
| [fb-win 库](../../crates/fb-win/src/capture/native.rs) | `live_topology_invalidation_and_rediscovery` | 注入过期显示器数量，再重新发现输出并取帧。仍需单独验证真实拔屏。 |
| [fb-win · live_dxgi](../../crates/fb-win/tests/live_dxgi.rs) | `desktop_duplication_live` | 各屏显示临时色卡，比较通道顺序。设置 `FB_CAPTURE_EVIDENCE` 时会向指定目录写 PNG。色卡检查不能证明逐通道色差为零。 |
| [floatbean · live_capture](../../crates/floatbean/tests/live_capture.rs) | `live_capture_select_encode_and_reopen` | 真实取景、框选、内存 PNG 编码、取消后重复打开。测试不写桌面像素文件。 |
| [fb-win · probe_editor_header](../../crates/fb-win/tests/probe_editor_header.rs) | `editor_header` | 测试编辑器须可见。该探针会将窗口左上 790 × 106 像素写入 `artifacts/dxgi-live/editor.png`，同名文件会被覆盖。 |
| [fb-win 库](../../crates/fb-win/src/hotkeys.rs) | `native_hotkey_conflict_preserves_binding_and_releases_on_rebind` | 临时注册全局组合键，检查冲突后原绑定仍可用，改绑后释放旧键。 |
| [floatbean 库](../../crates/floatbean/src/desktop_preferences.rs) | `startup_conflict_then_rebind_and_restart_with_saved_settings` | 模拟启动冲突，检查托盘提示、重新绑定和重启后的配置。 |

两项热键测试都需要 `FLOATBEAN_TEST_NATIVE_HOTKEYS=1` 和可用的 `Ctrl+Alt+Shift+数字` 组合。未显式启用时，测试函数会提前返回。此时即使 Cargo 报告成功，也没有验证系统热键。

## 监控与长稳

| Cargo 目标 | 测试 | 前置条件与观察点 |
| --- | --- | --- |
| [fb-win 库](../../crates/fb-win/src/metrics.rs) | `native_counters_are_readable` | Windows 计数器可用。检查 CPU 和内存，记录 GPU、磁盘和网络的可用性。 |
| [floatbean 库](../../crates/floatbean/src/monitor.rs) | `live_counters_reach_the_island_and_the_same_frozen_export` | 检查真实采样能进入灵动岛读数和同一份冻结快照。 |
| floatbean 库 | `live_pause_keeps_a_bounded_window_and_immutable_capture` | 预留 90 秒。检查暂停缺口、60 秒窗口和冻结快照不变。 |
| floatbean 库 | `trace_live_throughput` | 记录网络和磁盘读数。输出可能包含设备名称，归档前脱敏。 |
| floatbean 库 | `sampler_soak` | `FB_SAMPLER_CSV` 指向尚不存在的文件。运行 8 小时，检查采样缺失和内存取景周期。真实桌面、语言进程和安装包长稳另验。 |

## OCR、翻译与进程隔离

对安装物复测时，将 `FLOATBEAN_TEST_WORKER` 指向待测目录的 `fb-language.exe`。按测试准备匹配的 `fb_win.dll`、Windows OCR 语言能力和 `language/hy-mt3` 模型。记录实际子进程路径对应的构建版本，不在报告中保留用户目录。

| Cargo 目标 | 测试 | 前置条件与观察点 |
| --- | --- | --- |
| [floatbean · language_process](../../crates/floatbean/tests/language_process.rs) | `windows_worker_reads_a_synthetic_image_through_the_real_pipe` | 安装简体中文 OCR 能力，通过真实管道识别合成图。 |
| floatbean · language_process | `english_ocr_anchors` | 启用英文 OCR，检查英文测试图的首尾词。 |
| floatbean · language_process | `technical_literals_through_worker` | 加载 Hy-MT3，检查技术文本中的字面量。 |
| floatbean · language_process | `translation_idle_release` | 加载真实模型，保留完整的 60 秒空闲区间，检查释放时机。 |
| floatbean · language_process | `language_baseline` | 使用 Release 子进程、OCR 和模型，分开记录冷、热样本和内容失败。 |
| floatbean · language_process | `ocr_resources` | 比较 1280 × 720 和 3840 × 2160 合成图的识别结果与耗时。此项与 `language_baseline` 各需一个尚不存在的 `FB_BENCH_CSV` 输出文件。 |
| [fb-language · child_client](../../crates/fb-language/tests/child_client.rs) | `installed_hy_mt3_translates_both_directions_over_the_real_pipe` | 使用已部署的模型和真实管道，核对中英双向翻译。 |
| fb-language · child_client | `cancelled_cold_load_does_not_discard_immediate_retry` | 模型冷加载期间取消后立即重试，核对返回任务编号。 |
| fb-language · child_client | `container_denies_loopback` | 仅在隔离的 AppContainer 和受控监听器中判读。设置 `FLOATBEAN_PROBE_PORT`，结合进程退出码和监听端结果检查。 |
| fb-language · child_client | `interrupted_worker_drops_old_job_and_recovers` | 外部测试环境须能中断本次专用子进程。核对旧任务失败、新进程代次和重试结果。测试注释引用的旧脚本已移出仓库。 |

最后两项依赖独立的测试环境。回环探针会用系统错误码退出，普通 Cargo 成败不能判定隔离是否有效。参见 [T20 隔离对照](../reports/T20-language-privacy-r4.md)和 [T21 性能样本](../reports/T21-runtime-performance.md)。

## 回归矩阵仍需哪些证据

在[回归矩阵](../development/regression-matrix.csv)记录提交、安装包摘要、系统版本、设备前提、首次结果、复测结果和脱敏证据。没有对应设备或环境时标记未测。

- I01 至 I07、A01 覆盖前台连续输入、Esc、悬停折返、左右贴边、任务栏偏移、拔屏、减少动效、高对比和 200% 缩放。
- C01 至 C04 覆盖静止桌面、HDR、首笔及二次取景、取消与保存失败。用 100% 和 150% 两块屏复核贴图初始尺寸、跨屏移动、双击还原和第六张贴图提示。
- L01 至 L04、P01 覆盖同一签名候选的断网识别、遮挡后迟到结果、锁屏、解锁、重启与全进程出站审计。另按 [ADR 0008](0008-installer-handshake.md) 复核升级授权和失败恢复。
- M01 至 M06、S01 和 S02 需要真实设备、切换与暂停记录。核对截图时刻冻结的曲线没有纳入其后的采样。
- Q01 按[产品第 16 章](../FloatBean.md)核对热启动 OCR 与翻译的 P95，目标分别为 1.5 秒和 3 秒。另记正确性、失败样本和同一候选的整机 8 小时长稳结果。采样器的长稳结果只覆盖该组件。
