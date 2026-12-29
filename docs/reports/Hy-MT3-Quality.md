# Hy-MT3 生产翻译准确度专项 · 2026-12-29

Windows 本地 Release，Hy-MT3-1.8B ONNX INT4 CPU。按[执行表](FloatBean-Execution.md)将 95/100 和关键 20/20 作为每个方向的专项目标。双向未达标，功能与 R3/R4 继续，阶段八不发布结论不变。

## 测量边界

用同一工作树改动前后构建的 fb-language，紧邻同一份 language/hy-mt3 资源运行。每次新进程校验资源并加载一次。内置 --evaluate 直接调用生产 HyMt3::translate，绕过 OCR、自动判向、管道和 UI。每方向 100 句，五类各 20 句，各类前四句为关键项。逐字比较原始预测，空格、大小写、标点均计入，失败不剔除，P95 取第 95 条。得分不等于语义准确率。未改[语料](../../crates/fb-language/evaluation/parallel.tsv)或[评分器](../../crates/fb-language/src/evaluate.rs)，未使用参考译文作词典。[输入与二进制摘要](evidence/hy-quality-20261229/sha256.txt)。

| 运行 | 英译中 / 关键 | 中译英 / 关键 | 模型加载 ms | 短句 P95 ms 英中 / 中英 |
| --- | --- | --- | --- | --- |
| [原始](evidence/hy-quality-20261229/before/scores.tsv) | 20 / 3 | 36 / 7 | 3225 | 590 / 583 |
| [第一轮](evidence/hy-quality-20261229/after/scores.tsv) | 30 / 5 | 36 / 7 | 3464 | 567 / 564 |
| [第二轮](evidence/hy-quality-20261229/final/scores.tsv) | 31 / 5 | 36 / 7 | 3316 | 599 / 656 |
| [括号修正](evidence/hy-quality-20261229/call/scores.tsv) | 31 / 5 | 36 / 7 | 3572 | 696 / 624 |

原始[英中](evidence/hy-quality-20261229/before/en-zh.tsv)、[中英](evidence/hy-quality-20261229/before/zh-en.tsv)，最终[英中](evidence/hy-quality-20261229/call/en-zh.tsv)、[中英](evidence/hy-quality-20261229/call/zh-en.tsv)。短句数据不能替代 T21 的 80 词性能记录。

| 类别 | 英中前 → 后 | 中英前 → 后 |
| --- | --- | --- |
| 普通 | 6 → 6 | 8 → 8 |
| 错误提示 | 5 → 5 | 3 → 3 |
| 否定 | 5 → 5 | 7 → 7 |
| 数字 | 0 → 6 | 6 → 6 |
| 标识符 | 4 → 9 | 12 → 12 |

## 改动与复核

[技术文本处理](../../crates/fb-language/src/technical.rs)仅用于英译中。按形态识别路径、文件名、空参函数、驼峰、下划线、长选项和常见数值单位。第一轮仍把命令翻成货物测试，第二轮增加常用工具和子命令的识别，并排除 yes/no。按编号恢复原文，允许调序，缺失或重复时回退到原文重新推理，可能增加延迟。已有 FBX 前缀或超过 32 项时跳过替换。统一中文与字母数字间距。含空格的路径和未知命令仍可能拆分。中译英基线已保留技术串，本轮未改该方向。

- 第 61–80 条中，15%、09:45、-12、2.4.1 均保留，250 ms、19.99 USD 和 2.5 kg 不再改写单位。第 61 条仍把等待时间误作期限，第 72 条仍将验证码译作代码。第 64 条把文件大小译作尺寸，需改善上下文。
- 第 81–100 条中，userId、request_id、close_session()、cargo test、--offline 均保留。第 99 条虽保住选项，仍出现“通行证”的误译。第 96 条 null 被译为空。第 95 条由原先命中变为“首先阅读 README.md 文件。”，保留这条退步。
- 第 41–60 条中，禁止覆盖、未上传、无法撤销均保留否定。第 21–40 条中，请求超时、证书过期、恢复失败和只读含义保留，第 38、39 条档案、过程仍偏离软件语境。中译英第 49 条把任务译为 mission，第 66 条将会议开始改成过去时。下一步需用未参与调优的盲测集复核语境和时态。

## 英文 OCR

[独立复现](evidence/hy-quality-20261229/ocr.log)通过真实管道提交 T21 同一 1280×720 合成图。garden 正确，soon 读为 s 00 n，多处 the 夹入汉字。错误在翻译前已出现。[本机包记录](evidence/hy-quality-20261229/ocr-packages.txt)仅见 zh-cn，[引擎选择](../../crates/fb-win/src/ocr.rs)优先中文，成功即返回。仍需英语引擎对照和混排回归，单独安装英文包也无法保证自动选用。未更改系统、网络或锁屏，未采集桌面。此项继续失败。

## 真实管道补测

[测试入口](../../crates/floatbean/tests/language_process.rs)另用 Windows 路径、Unix 路径、空参函数各双向一条，不计入固定语料。显式源语言，经管道与 TranslationService 转发。[原始](evidence/hy-quality-20261229/before/pipe.txt)和[第二轮](evidence/hy-quality-20261229/final/pipe.txt)均保住 6 个原串，但第二轮把调用 refreshToken() 译成拨打。起初断言只查字面保留，因此仍显示通过。改为在模型输入保留空括号并校验完整标记，[复测](evidence/hy-quality-20261229/pipe-call.txt)恢复调用。新增此误译的回归断言，实测[第二轮失败](evidence/hy-quality-20261229/final/regression.txt)、[修正后通过](evidence/hy-quality-20261229/call/regression.txt)。两轮固定语料 200 条预测逐字一致，四轮均无推理报错。最终短句 P95 高于基线，测量期间有编译活动，不能据单轮归因。

## 复现

在已备好 language/hy-mt3 与 fb_win.dll 的独立工作目录，使用未占用的新输出目录。下例使用本机暂存位置。

~~~powershell
cargo build --locked --offline --release -p fb-language
Copy-Item target/release/fb-language.exe target/phase7/quality-repro.exe
$env:FLOATBEAN_TEST_WORKER = (Resolve-Path target/phase7/quality-repro.exe).Path
& $env:FLOATBEAN_TEST_WORKER --evaluate (Join-Path 'target' ([guid]::NewGuid().ToString()))
cargo test --locked --offline -p floatbean --test language_process -- --ignored --exact technical_literals_through_worker --nocapture
cargo test --locked --offline -p floatbean --test language_process -- --ignored --exact english_ocr_anchors
~~~

[fb-language 回归](evidence/hy-quality-20261229/tests.txt)通过 50，忽略 4。工作区格式及 fb-language 全目标 Clippy 无警告。最后一条 OCR 测试在当前环境失败，单列记录。
