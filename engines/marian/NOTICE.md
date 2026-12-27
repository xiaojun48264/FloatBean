# FloatBean 本地翻译资源

语言进程协议 1，资源版本 `opus-mt-int8-beam4-v1`。本地使用 Xenova 转换的 OPUS-MT 量化 ONNX 权重，原作者为 Helsinki-NLP / OPUS-MT。本项目增加了 Rust 推理适配、四候选解码和中文标点处理，未对上游权重进行训练。

| 方向 | 模型卡与许可 | 量化资源与固定修订 |
| --- | --- | --- |
| 英文到简体中文 | [Helsinki-NLP/opus-mt-en-zh](https://huggingface.co/Helsinki-NLP/opus-mt-en-zh) · [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0) | [Xenova 046f55a](https://huggingface.co/Xenova/opus-mt-en-zh/tree/046f55aec303cdee3e0318604406d4df20f1e8ea) |
| 简体中文到英文 | [Helsinki-NLP/opus-mt-zh-en](https://huggingface.co/Helsinki-NLP/opus-mt-zh-en) · [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [Xenova 39d480d](https://huggingface.co/Xenova/opus-mt-zh-en/tree/39d480d52a9ea3065a1f117adfe4dbc55de10e6f) |

每个方向包含独立的 `source.spm`、`vocab.json`、`config.json`、编码器与解码器。文件长度与 SHA-256 见 `files.sha256`。编码器接收 int64 的 input_ids 和 attention_mask，返回 float32 的 last_hidden_state。解码器接收 input_ids、encoder_attention_mask 和 encoder_hidden_states，输出 logits。隐藏维数 512，词表大小 65001。输入上限为 511 个源词元加结束符。

运行库采用 [Microsoft ONNX Runtime 1.24.2](https://github.com/microsoft/onnxruntime/releases/tag/v1.24.2) Windows x64 CPU 版，随附许可与第三方声明。安装后的应用只读本地文件。分发前仍需对模型、转换产物、依赖与安装包进行许可复核。
