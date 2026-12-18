# Research: Qwen Embeddings

Researched 2026-12-18 against master `096a75f` and publisher metadata. No production model was downloaded or loaded during planning.

## Engine reuse requires a real embedding operation

**Decision**: Extend the vendored dense qwen3 implementation and preserve the current chat model.

`patches/rusting-strata/src/config.rs` recognizes qwen3. However, `agentix-qwen-worker/src/main.rs` validates only qwen4exp and its fixed chat vocabulary, and `agentix-qwen/src/engine.rs` returns vocabulary logits. Architecture support alone does not make the worker embedding-ready.

`model.rs::step_h` and `gpu_model.rs::hidden` expose the residual before final learned normalization. The existing head applies `output_norm.weight` and epsilon before vocabulary projection. `gpu_model/prefill.rs` contains the corresponding GPU boundary. Add a separate CPU/CUDA operation that stops after learned normalization. `Model::embed` is token-table lookup, not sentence embedding.

Keep attention state across prefill chunks of one input and reset between documents. Disabling all state would break chunked causal inference. Preserve dedicated owner-thread resource lifetimes and the expert-cache changes in `patches/rusting-strata/AGENTIX-MODIFICATIONS.md`.

**Rejected**: Reusing the chat tokenizer, returning an unnormalized residual, mean pooling, sampling tokens, or replacing the working chat checkpoint.

## Immutable published artifacts

**Decision**: Official Qwen3-Embedding-0.6B Q8_0, initially 1024 dimensions.

Metadata from the [official GGUF repository API](https://huggingface.co/api/models/Qwen/Qwen3-Embedding-0.6B-GGUF?blobs=true):

| Item | Pin |
|---|---|
| GGUF revision | `370f27d7550e0def9b39c1f16d3fbaa13aa67728` |
| Filename | `Qwen3-Embedding-0.6B-Q8_0.gguf` |
| SHA-256 | `06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439` |
| Bytes | `639150592` |
| Checkpoint/tokenizer repository | `Qwen/Qwen3-Embedding-0.6B` |
| Checkpoint revision | `97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3` |

Nix must fetch exact revisions and verify content, including tokenizer.json, tokenizer configuration, and special-token data. Include their content hashes in the profile. The published LFS digest is a pin, not proof that this workspace has verified a downloaded model. File size excludes runtime memory.

The [pinned model configuration](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/blob/97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3/config.json) specifies dense qwen3, 28 layers, hidden size 1024, 16 query heads, 8 KV heads, head dimension 128, RMS epsilon 1e-6, RoPE theta 1000000, and tied word embeddings. Validate GGUF metadata rather than carrying over chat assumptions.

## Tokenization and pooling

The [publisher examples](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B) select the last non-padding hidden state, then L2-normalize. Queries use `Instruct: {task}\nQuery:{query}`; documents remain raw. The examples do not establish a requirement to append `<|endoftext|>`.

The [pinned tokenizer configuration](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/blob/97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3/tokenizer_config.json) has `add_bos_token=false`, no BOS token, EOS `<|im_end|>`, and pad `<|endoftext|>`. Its EOS field differs from the model configuration; neither field alone specifies encoding-time insertion. Capture actual reference token IDs, including tokenizer postprocessing, whitespace, Unicode, and special-token-like text. Assert token equality before vector comparison.

For reduced dimensions, slice the hidden-state prefix before L2 normalization. Full 1024 dimensions is the initial gate. Compare the same Q8 artifact against a pinned llama.cpp last-pooling reference. Separately report differences against the official checkpoint, without assuming identical tolerance across quantizations.

**Rejected**: Inferring EOS insertion from LAST metadata, heuristic query detection, or query formatting duplicated across clients.

Implementation-time verification: the pinned tokenizer.json contains NFC normalization and a Sequence/TemplateProcessing postprocessor appending `<|endoftext|>` (151643). Thus this artifact does append EOS, based on direct tokenizer evidence. A plain llama.cpp `str_to_token(AddBos::Never)` omits it; the reference runner explicitly reproduces the verified suffix and compares token IDs before comparing vectors. The service uses the tokenizer postprocessor directly and must not append a duplicate.

## Resource ownership

The worker has one engine and generation semaphore today. `agentix-qwen-worker/src/gpu.rs::Managed::prepare` reserves model peak and reclaimable expert cache. Dense embedding weights require nonreclaimable accounting, not an expert-cache lease. The coordinator tracks owners by role; use `qwen-embedding` alongside `qwen`, with same-process ownership and reconciliation tests.

Independent threads isolate state, not GPU execution. Bound inputs, prioritize query embeddings between documents, and measure contention. Admit persistent weights plus peak working memory before readiness. Refuse admission visibly when necessary; do not silently fall back to CPU or evict live chat state.

## Storage and retrieval

`agentix-store/src/lib.rs` and `transport.rs` currently identify vectors by model and dimensions; defaults are Jina/1536. `agentix-search/src/embed.rs` sends raw queries. `agentix-indexer/src/ingest/embed.rs` sends raw documents and uses empty-input probes/management calls. These require a coordinated profile contract.

Equal dimensions do not make different models, tokenizers, pooling, or query instructions compatible. Extend metadata and remote handshakes, rejecting incompatible clients. Collection names are fixed; use a separate store directory for the new generation.

The [Jina publisher instructions](https://huggingface.co/jinaai/jina-code-embeddings-1.5b-GGUF) also prescribe last pooling and task preparation. Existing behavior is not automatically a valid baseline. Freeze a known working reference or mark the non-regression gate blocked. Do not silently change the old pipeline while labeling its results the original baseline. Preserve archived 022 benchmark material; copy only useful fixtures into a new versioned evaluation set and freeze judgments before tuning.

## Conditional retirement

The gateway sends both embedding endpoints and `/v1/responses` to llama. Qwen currently exposes chat, not Responses. The llama Responses implementation includes JSON-schema/grammar conversion, which a simple chat proxy would not preserve. Ollama management routes and other local model identities also depend on llama. Whisper is independent.

Inventory actual clients first. Retain the optional backend for other deployments. Unused unsupported routes can receive documented local errors; used behavior needs a tested replacement or an explicit separate retirement decision. Embedding success alone does not justify removal.

## Scope and remaining evidence

No training, Qwen4 dependency, second public service, or replacement chat model. Architectural decisions are resolved. Actual Nix content verification, pinned reference-tool revision and golden outputs, and measured acceptance results are implementation evidence required before their respective gates pass.
