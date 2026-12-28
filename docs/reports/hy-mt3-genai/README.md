# Hy-MT3 ORT GenAI CPU 复测

- model: `tencent/Hy-MT3-1.8B`
- revision: `3e6f986e50bc409f31168973183bf653b236174d`
- builder: `onnxruntime-genai 0.20.0`
- execution provider: `cpu`
- precision: `int4`
- decode: greedy (`do_sample=false`)
- prompts: official model-card English prompt for en-zh and Chinese prompt for zh-en
- corpus: `crates/fb-language/evaluation/parallel.tsv`
- comparison: ordinal exact match, no normalization

| direction | exact | critical exact | p95 ms |
| --- | ---: | ---: | ---: |
| en-zh | 31/100 | 3/20 | 597 |
| zh-en | 47/100 | 9/20 | 553 |

`zh-en.tsv` is the official Chinese-prompt run. `zh-en-english-prompt.tsv` is retained to show the prompt sensitivity run (35/100, 5/20, P95 601 ms). The TSV files preserve the generated prediction, reference, exact flag and per-row latency. They are evidence only and are not production model resources.
