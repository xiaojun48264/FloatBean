# Windows 运行时资源专项验收

2026-12-29，Windows 11 x64，i5-13600KF、20 逻辑处理器、约 32 GiB 内存。沿用[阶段七环境](T21-runtime-performance.md)，同一工作树构建前后两个 Release 工作进程与 DLL。只使用合成文字卡和固定短句，不抓取桌面，不改变输入、网络或锁屏。**4K OCR 峰值工作集下降约 31%，Q01 仍失败，不发布。**

## OCR 内存与延迟

[语言进程](../../crates/fb-language/src/lib.rs)原先读取整帧后复制像素，构造裁切对象时又拼一次完整载荷来检查 8 字节前缀。现在先核对消息方向、轮次、尺寸和长度，直接读入裁切对象。独立构造裁切对象也只在栈上校验前缀。[Windows OCR](../../crates/fb-win/src/ocr.rs)在写入 DataWriter 后就释放 BGRA 临时数组。遮挡处理、协议上限和语言选择不变。

每版 4 轮，每轮依次启动两个独立进程。每种尺寸各 1 次冷请求和 20 次热请求。调试版测试宿主经真实管道提交同一张中英数字混排卡，计时从创建任务到收到结果。每 50 ms 读取进程累计峰值工作集，取退出前最后一次成功读数，可能遗漏最后一个间隔。CPU 时间和句柄也是末次观察值。工作集含共享页，不能套用空闲私有工作集预算。

| 尺寸 | 修改前峰值范围 MiB | 修改后峰值范围 MiB | 热中位数 ms | 热 P95 ms |
| --- | ---: | ---: | ---: | ---: |
| 1280 × 720 | 37.46–37.50 | 30.42–30.49 | 44.16 → 42.52 | 56.245 → 57.995 |
| 3840 × 2160 | 204.64–204.70 | 141.34–141.41 | 251.13 → 239.34 | 297.375 → 290.590 |

每版每尺寸 80 次热样本合并，P95 取第 76 个。336 次请求均返回并命中“设置”、12345 和 Request，同尺寸识别全文摘要一致。前两轮 720p 热 P95 均上升，追加交叉复测后合计仍增加 1.75 ms。只确认内存收益。

原始记录按执行顺序排列。每个目录的 ocr.csv 含逐次结果，worker.csv 按启动顺序对应 720p 和 4K，build.csv 记录两个二进制的 SHA256。

| 轮次 | 第一次 | 第二次 |
| --- | --- | --- |
| 1 | [前](evidence/runtime/before/) | [后](evidence/runtime/after/) |
| 2 | [后](evidence/runtime/after2/) | [前](evidence/runtime/before2/) |
| 3 | [前](evidence/runtime/before3/) | [后](evidence/runtime/after3/) |
| 4 | [后](evidence/runtime/after4/) | [前](evidence/runtime/before4/) |

## 监控与翻译

- 阶段七监控组件两个窗口 CPU 均值为 0.096% 和 0.135%。GPU、物理盘、逻辑盘和网络查询各用独立线程，共享 500 ms 截止时间。[本机读取](evidence/runtime/counters.log)取得 CPU、内存及 GPU 2 组、磁盘 5 组、网络 17 组。未改采样周期，历史窗口迟到仍待排查。
- [真实 Hy-MT3 队列](evidence/runtime/translation.log)连续提交 3 条相同短句，第 4 条返回 WouldBlock。3 条在同一轮次按序完成，首条含握手、校验和加载共 3578 ms，后两条间隔 464 和 475 ms。只检查路由与目标语言。模型按需加载，保留 15 项完整性校验。
- [空闲采样](evidence/runtime/idle.csv)从进程年龄 12.0 秒到 63.6 秒，工作集约 1.67 GiB，累计 CPU 时间无增加。客户端每 10 ms 轮询，末次结果后 60092 ms 观察到工作进程已回收。外部采样器等待 PID 退出后读取 ExitTime 得到无效负时长，保留原日志，计时采用客户端单调时钟。

## 复现和未验项

前后两个目录各放同次构建的 fb-language.exe 和 fb_win.dll。OCR 对照不放权重。每次给[采样脚本](../../scripts/Measure-OcrResources.ps1)新的输出目录。空闲测试需另备带 language/hy-mt3 的完整工作进程。

~~~powershell
cargo build --offline --locked --release -p fb-language -p fb-win
./scripts/Measure-OcrResources.ps1 -Worker ./target/resource-after/fb-language.exe -OutputDirectory ./target/ocr-new
$env:FLOATBEAN_TEST_WORKER = (Resolve-Path ./target/resource-idle/fb-language.exe).Path
cargo test --locked --offline -p floatbean --test language_process -- --ignored --exact translation_idle_release --nocapture
~~~

[自动回归](evidence/runtime/tests.log)覆盖 fb-language、fb-wire 与 fb-win 监控筛选，67 项通过，5 项默认忽略，其中原生计数器另跑通过。新增检查截断、长度不符时不读取像素、精确读取且不吞下一帧。[Clippy](evidence/runtime/clippy.log)通过。真实 OCR 和空闲回收见[测试入口](../../crates/floatbean/tests/language_process.rs)。

[产品第 16 章](../FloatBean.md)和[架构第 17 章](../architecture/FloatBean-Architecture.md)要求的标准整机尚未覆盖。英文 OCR 首尾词失败和 80 词英译中热 P95 5.133 / 4.505 秒超预算仍保留。签名安装物全进程常驻、交互延迟、DXGI 与 UI 联动长稳、物理多屏和锁屏均未在本专项重新验收。[发布决定](T23-release-candidate.md)不变。
