# FloatBean offline translation resources

Resource version `hy-mt3-1.8b-ort-int4-v1` for Windows x64 CPU.

[Hy-MT3-1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B/tree/3e6f986e50bc409f31168973183bf653b236174d)
is Copyright (C) 2026 Tencent. See LICENSE.txt for the original license.
FloatBean converts the published safetensors and tokenizer metadata to ONNX
Runtime GenAI format and quantizes the model for INT4 CPU inference.
No additional training was performed.

The Windows runtime binaries come from Microsoft's Python wheels for
[ONNX Runtime GenAI 0.20.0](https://pypi.org/project/onnxruntime-genai/0.20.0/)
and [ONNX Runtime 1.32.0](https://pypi.org/project/onnxruntime/1.32.0/).
See the LICENSE and ThirdPartyNotices.txt files under onnxruntime_genai/
and onnxruntime/ respectively.