# 离线翻译候选模型评估

本报告记录在现有 Marian 引擎质量门之前进行的候选模型检查。评估没有修改生产代码、发布门槛或固定语料，也没有提交模型权重、缓存或评测预测。

## 判定标准

沿用 [离线翻译报告](FloatBean-Offline-Translation.md) 和产品第 16 节的发布条件。每个方向使用 `crates/fb-language/evaluation/parallel.tsv` 的 100 条独立样本。计分是源文本、预测和参考译文的逐字完全匹配，关键项必须 20/20，整体必须至少 95/100。语义接近、大小写差异、空格差异和标点差异都不能计为完全匹配。

## Neurora OPUS-Tatoeba Marian

两个仓库的模型卡声明 Apache-2.0，架构为 `MarianMTModel`。评估固定到下列 Hugging Face revision，避免浮动的 `main` 分支改变结果。

| 方向 | 仓库 | revision | `model.safetensors` 大小 | SHA-256 |
| --- | --- | --- | ---: | --- |
| 英译中 | `Neurora/opus-tatoeba-eng-zho` | `407b6dab790b6a1a78da3457d44f67b6e96d3063` | 221,558,314 | `f681d8cc532a209a7dc41a4d784b28e242e1a7d8476308954fef7db658b9b626` |
| 中译英 | `Neurora/opus-tatoeba-zho-eng` | `f2b4002d6abf4da2c48b46b764269e2ac0d516c3` | 221,558,314 | `e652560e11879dac112051f08711cbf41257a05b9229c911495bd3ae1ebcef3b` |

英译中模型卡要求在源文本前加入 `>>cmn_Hans<<` 目标语言标记。推理使用本地权重、SentencePiece 和四束搜索，输入直接来自语料源列，未经过 OCR、自动语言判断或答案替换。

| 方向 | 完全匹配 | 关键匹配 | 加载 | 推理 P95 | 判定 |
| --- | ---: | ---: | ---: | ---: | --- |
| 英译中 | 2/100 | 0/20 | 1,047 ms | 209 ms | 未通过 |
| 中译英 | 21/100 | 4/20 | 931 ms | 254 ms | 未通过 |

典型失败包括英译中把 `64 MiB` 译为“64米贝”，改写 `userId`、`config.json`、`cargo test` 和 `request_id`，并丢失 `close_session()`。中译英关键样本仍出现“Could not close temporary folder: %s”等与源句无关的输出。两个方向都没有接近 95/100 或 20/20，因此没有恢复任何翻译入口。

### ONNX 转换检查

对英译中权重做了独立的手工转换可行性试验。使用 PyTorch Marian 编码器和解码器包装器，以 opset 17、`dynamo=False` 导出，再用 ONNX Runtime 动态 QInt8 权重量化。导出的图具有现有引擎所需的输入边界。

| 图 | 大小 | SHA-256 |
| --- | ---: | --- |
| `encoder_model_quantized.onnx` | 52,788,978 | `85e5826af82468b69d77c820898b318d487edba6bd23fbbc8e2caf0ae14465c2` |
| `decoder_model_quantized.onnx` | 92,591,652 | `5793bf45c3f17e94ee26d19256ae759ee029b86de6acad82e9a9284d1b67ef77` |

这些文件只存在于临时评估目录，未写入 `engines/marian`，也未形成发布清单。转换试验只覆盖英译中，尚未对中译英单独转换、校验、复测或在 ORT 1.24.2 下完成端到端确认。此前尝试使用 Optimum 导出器时，当前临时环境的 Optimum 与 PyTorch 内部 ONNX API 不兼容，因此不能把 Optimum 命令当作可复现的项目转换流程。手工转换的存在也不代表模型质量达到发布门槛。

## Hy-MT3-1.8B

官方仓库 `tencent/Hy-MT3-1.8B` 的模型卡和 `LICENSE.txt` 声明 Apache-2.0。权重为 3,582,202,056 字节的 `model.safetensors`，模型是 HunYuanDenseV1 decoder-only 架构，使用聊天模板和翻译指令生成结果。它不是现有 Marian 编码器、解码器和 SentencePiece 词表接口的替代品。

已检查的可信 ONNX 产物是 `konstbet/Hy-MT3-1.8B-ONNX`，revision `bbd5b9b1774028a4da4a780fffc3826b069f8227`。该仓库继承 Apache-2.0，提供 1,074,841,600 字节的 `model_q4f16.onnx_data`。模型卡说明它由 ONNX Runtime GenAI 0.17.1 的 `webgpu` builder 生成，并依赖 `GroupQueryAttention`、`MatMulNBits`、`GatherBlockQuantized` 等融合算子。现有项目锁定 Windows x64 ONNX Runtime 1.24.2 CPU Marian 引擎，不能直接加载该图。官方 3.58 GB 权重和当前工作区均未下载或提交，因而本轮没有伪造 20 条关键项分数。该候选应保留为后续独立 decoder-only/GenAI 研究，不应接入当前生产路径。

## 结论

Neurora 两个方向都未达到 95% 整体和 20/20 关键项，且仅完成英译中手工 ONNX 转换验证。Hy-MT3-1.8B 虽有 Apache-2.0 权重和第三方 ONNX 产物，但架构、运行时和资源规模均与当前独立 Marian 引擎不兼容。本次评估不改变翻译质量门，也不恢复划词、结果卡或托盘翻译入口。下一步需要在不改变门槛的前提下，准备新的盲测语料，分别完成候选模型的双向质量、技术标识符保真、许可、转换、断网和冷启动验证。

## 复现记录

实验脚本和下载缓存位于临时目录 `tmp/neurora`，未纳入 Git。核心步骤如下，命令只用于评估，不会修改发布资源。

```powershell
py -3.14 -m venv tmp\neurora-venv
tmp\neurora-venv\Scripts\pip.exe install torch transformers sentencepiece safetensors onnx onnxruntime
tmp\neurora-venv\Scripts\python.exe tmp\eval_neurora.py
tmp\neurora-venv\Scripts\python.exe tmp\manual_export.py
```
