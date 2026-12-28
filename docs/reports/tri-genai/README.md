# Tri-1.8B Translation ORT GenAI CPU 复测

- model: `trillionlabs/Tri-1.8B-Translation`
- revision: `7f64c04dbd69381a8c240a8afa7e6b51ddcd661e`
- license: Apache-2.0
- builder: `onnxruntime-genai 0.20.0`
- execution provider: `cpu`
- precision: `int4`
- prompt: model-card format with `<zh>` or `<en>` target tag
- corpus: `crates/fb-language/evaluation/parallel.tsv`
- comparison: ordinal exact match, no normalization

| direction | exact | critical exact | p95 ms |
| --- | ---: | ---: | ---: |
| en-zh | 9/100 | 1/20 | 518 |
| zh-en | 27/100 | 1/20 | 522 |

The official safetensors export loaded and converted successfully. The third-party Q4_K_M GGUF was also checked and rejected because ORT GenAI reported a tensor shape mismatch during import. The archived TSV files are evidence only and are not production model resources.
