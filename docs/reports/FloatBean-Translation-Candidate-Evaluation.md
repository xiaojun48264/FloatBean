# 离线翻译候选模型评估

本报告记录历史 Marian 阶段的候选模型检查。当前生产路径见[Windows 双向实测](Windows-Translation-Phase2.md)。评估没有修改生产代码、发布门槛或固定语料，也没有提交模型权重或缓存。Hy-MT3 的独立 ORT CPU 预测作为审查证据归档在 [`hy-mt3-genai`](hy-mt3-genai/) 目录，未被生产服务读取。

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

官方仓库 `tencent/Hy-MT3-1.8B` 的模型卡和 `LICENSE.txt` 声明 Apache-2.0。固定 revision `3e6f986e50bc409f31168973183bf653b236174d` 的 `model.safetensors` 为 3,582,202,056 字节，SHA-256 为 `60f9eeed302c887606f4fee9e96a3113b751123a5132651fdcfd39f2a82bf9f6`。模型是 HunYuanDenseV1 decoder-only 架构，使用聊天模板和翻译指令生成结果。它不是现有 Marian 编码器、解码器和 SentencePiece 词表接口的替代品。

已检查的可信 ONNX 产物是 `konstbet/Hy-MT3-1.8B-ONNX`，revision `bbd5b9b1774028a4da4a780fffc3826b069f8227`。该仓库继承 Apache-2.0，`model_q4f16.onnx_data` 为 1,074,841,600 字节，SHA-256 为 `0d8ad84eb99cb277de265b90e0a575c5fddb34b81ab6988826b61cd56115b126`。模型卡说明它由 ONNX Runtime GenAI 0.17.1 的 `webgpu` builder 生成，并依赖 `GroupQueryAttention`、`MatMulNBits`、`GatherBlockQuantized` 等融合算子。它没有 `genai_config.json`，不能直接用 ORT GenAI Python API 打开，且没有按当前项目 CPU 运行库完成集成。

### 官方 ORT GenAI CPU 转换和复测

为验证它是否只是接口不兼容，使用 ONNX Runtime GenAI 0.20.0 builder 从官方权重生成了独立的 CPU INT4 包。命令如下，`hf_token=false` 只关闭登录令牌发送，不改变模型文件。

```powershell
python -m onnxruntime_genai.models.builder `
  -m tencent/Hy-MT3-1.8B `
  -o artifacts/hy-mt3-genai-cpu-int4-v3 `
  -p int4 -e cpu --extra_options hf_token=false
```

生成目录包含 `genai_config.json`、`model.onnx` 和外部权重、`tokenizer.json` 及聊天模板。CPU `og.Model(...)` 加载成功，加载时间约 2.2 秒。关键产物如下，文件保留在本地评估目录，没有提交到 Git。

| 文件 | 大小 | SHA-256 |
| --- | ---: | --- |
| `genai_config.json` | 1,717 | `56169c24a1f6e60cb30202a25f42a8c32a086b837ee4dc5cd4040c6490250c19` |
| `model.onnx` | 356,916 | `deda3ab5a61ea84599423c0e276c911a6c7e71684bdd36a8ea6207e4ab406efe` |
| `model.onnx.data` | 1,254,119,936 | `cb51aa6ca17315fb0ab9a3ed1c41f79d9e2ec8207d6eb22d40505eb831a3c321` |

推理使用模型官方聊天模板和贪心解码，提示词只要求输出翻译结果。结果直接与固定语料参考列逐字比较，没有同义词、标点、空格或答案替换。独立 100 条双向结果如下。

| 方向 | 完全匹配 | 关键匹配 | 平均推理 | P95 | 判定 |
| --- | ---: | ---: | ---: | ---: | --- |
| 英译中 | 31/100 | 3/20 | 472 ms | 597 ms | 未通过 |
| 中译英 | 47/100 | 9/20 | 445 ms | 553 ms | 未通过 |

中译英复测采用模型卡推荐的中文任务提示，英译中采用模型卡推荐的英文任务提示。失败集中在固定产品术语和格式保真，例如英译中把 `userId` 改成“用户ID”、把 `64 MiB` 改写成中文单位，中译英会增加或删减冠词并改写 `close_session()` 周围的句式。采用官方提示后中译英提升到 47/100 和 9/20，但仍远低于 95/100 与 20/20，不能接入生产翻译服务。

## 其他 Apache-2.0 候选筛查

| 候选 | 许可或限制 | 结果 |
| --- | --- | --- |
| `DALabCommunity/Haidass-Translate2.0-143M` revision `1bc13116b370051b321bb1e51874ff9bdd078a77` | Apache-2.0，decoder-only，约 588 MB | 英译中 5/100、0/20；中译英 26/100、3/20。未通过。 |
| `DDDSSS/translation_en-zh` revision `ac57c7bf380872c581fdbebcae5b5f3fc5eeb612` | Apache-2.0，仅英译中 | 英译中 8/100、1/20。未通过，且没有对应中译英模型。 |
| `google/madlad400-3b-mt` revision `fa184c675da0b5c9e1c8694fccd4e12e2d422094` | Apache-2.0，提供 Q4 GGUF | ORT GenAI 0.20.0 builder 明确返回 `NotImplementedError: model is not currently supported`，因此无法形成本项目要求的 ONNX/CPU 包。 |
| `NeuraFusionAI/meta-translation-chinese-english-model` | Apache-2.0，T5-small，仅中文到英文 | 模型卡记录 Exact Match 为 0.0，且没有英译中方向，排除。 |
| `PatSnap/Hiro-Translation` | Apache-2.0，约 16.9 GB，模型卡只声明中文语言 | 没有双向中英规格，未进入独立语料评测。 |

### Tri-1.8B Translation

`trillionlabs/Tri-1.8B-Translation` revision `7f64c04dbd69381a8c240a8afa7e6b51ddcd661e` 的模型卡声明 Apache-2.0，支持英、韩、日、中互译。第三方 `Q4_K_M` GGUF 为 1,143,790,432 字节，但 ORT GenAI 导入时出现 `shape '[2048, 2048]' is invalid for input of size 2359296`，没有把该 GGUF 当作可运行产物。随后使用官方 7.23GB safetensors 权重生成了独立 INT4 CPU 包，`genai_config.json`、`model.onnx` 和 `model.onnx.data` 的 SHA-256 分别为 `e5e7209cc7676a0d37783fd1e8e19576a3d706ef62b18ebb6a8b16c78ed337ed`、`23222ef5fdd3ca722c5f2a9a430c65433b212b193396eb2d48010124d0468cff` 和 `0b75e9d9e270016d874618dbe1081395a3e08887baa2fe0647e1fce8a90d2e54`。

按模型卡要求在提示词末尾加入 `<zh>` 或 `<en>` 目标标签，CPU 运行和独立语料复测结果如下。

| 方向 | 完全匹配 | 关键匹配 | 推理 P95 | 判定 |
| --- | ---: | ---: | ---: | --- |
| 英译中 | 9/100 | 1/20 | 518 ms | 未通过 |
| 中译英 | 27/100 | 1/20 | 522 ms | 未通过 |

Tri 的 ONNX/CPU 转换成功，但质量远低于发布门槛，不能接入生产服务。

上述候选没有一个同时满足双向 95/100 和 20/20。`rikai-translate/Rikai-Chinese-English-Translation-0.5B` 虽有 Apache-2.0 文件，但模型本身受 rikai Community License 约束，商业使用存在收入门槛，排除在发布候选之外。

## 结论

Neurora、Haidass、DDDSSS、Tri 和 Hy-MT3 两个方向都未达到 95% 整体和 20/20 关键项。Hy-MT3 和 Tri 已完成独立 ORT GenAI INT4 CPU 转换和可加载性验证，但质量仍严重不达标。MADLAD-400 的 ORT CPU builder 不支持，不能把 GGUF 文件误称为已集成的 ONNX 服务。当时的入口关闭决定已被阶段二取代。当前 Hy-MT3 入口按资源可用性启用，准确度单独复测，R3/R4 继续推进。

## 复现记录

实验脚本和下载缓存位于临时目录和被忽略的 `artifacts/` 目录，未纳入 Git。核心步骤如下，命令只用于评估，不会修改发布资源。

```powershell
py -3.14 -m venv tmp\neurora-venv
tmp\neurora-venv\Scripts\pip.exe install torch transformers sentencepiece safetensors onnx onnxruntime
tmp\neurora-venv\Scripts\python.exe tmp\eval_neurora.py
tmp\neurora-venv\Scripts\python.exe tmp\manual_export.py
python -m onnxruntime_genai.models.builder -m tencent/Hy-MT3-1.8B -o artifacts/hy-mt3-genai-cpu-int4-v3 -p int4 -e cpu --extra_options hf_token=false
```
