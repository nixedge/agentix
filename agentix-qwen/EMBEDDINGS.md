# Qwen3 embeddings

The Qwen worker can preload Qwen3-Embedding-0.6B alongside its chat model. The embedding role has its own tokenizer, owner thread, attention state, bounded queue, and dense GPU lease. It uses the existing Unix socket and gateway; it does not add another public service.

The forward pass returns the last token's hidden state after learned final RMSNorm, without vocabulary projection. The pinned tokenizer applies NFC and appends EOS through its postprocessor. Documents are unprefixed; queries use the profile's instruction. Dimension slicing precedes L2 normalization. Attention state persists across chunks within an input and resets between inputs.

## Numerical checks

Normal workspace tests use the small nonzero Nix fixture. To explicitly run its CUDA parity check locally:

```bash
nix develop .#qwen --command cargo test -p agentix-qwen --test embeddings cuda_dense_hidden_matches_cpu_across_chunks_and_short_inputs -- --ignored --exact --nocapture
```

For independent same-artifact Q8 parity, resolve the pinned files through Nix and use a new report directory. These commands load the actual embedding model on the local GPU; the reference uses CPU llama.cpp from Cargo.lock.

```bash
model=$(nix build .#qwen-embedding-model --no-link --print-out-paths)
tokenizer=$(nix build .#qwen-embedding-tokenizer --no-link --print-out-paths)
tokenizer_config=$(nix build .#qwen-embedding-tokenizer-config --no-link --print-out-paths)
report=$(mktemp -d /tmp/agentix-embedding-parity.XXXXXX)
nix develop .#qwen --command cargo run -p agentix-qwen --example embedding-vectors -- "$model" "$tokenizer" "$tokenizer_config" specs/040-qwen-embeddings/validation/cases.json cuda > "$report/qwen.jsonl"
nix develop .#workspace-tests --command cargo run -p agentix-llama --example embedding-reference -- "$model" "$report/qwen.jsonl" > "$report/reference.jsonl"
nix develop .#qwen --command cargo run -p agentix-qwen --example embedding-vectors -- "$model" "$tokenizer" "$tokenizer_config" specs/040-qwen-embeddings/validation/cases.json cuda "$report/reference.jsonl" > "$report/parity.jsonl"
```

The comparison rejects different token IDs, invalid vectors and cosine below 0.999. Keep these numerical checks separate from judged retrieval evaluation and target-hardware concurrency measurements.

## Artifacts and configuration

Nix outputs pin and verify the model and tokenizer:

```bash
nix build .#qwen-embedding-model .#qwen-embedding-tokenizer .#qwen-embedding-tokenizer-config .#qwen-embedding-profile --no-link --print-out-paths
```

Enable `services.agentix.qwen.embedding.enable` in a deployment that already has the Qwen worker configured. Defaults select the pinned Q8 artifact, a 1024-dimensional profile, an 8192-token input limit, 256-token prefill chunks, 16 inputs/16384 tokens per batch, and eight waiting requests. The HTTP body ceiling is 1 MiB. Chat settings remain separate. CPU and CUDA are supported explicitly; there is no automatic backend fallback.

With shared GPU admission enabled, provide a separately measured `services.agentix.gpu.plans."Qwen/Qwen3-Embedding-0.6B"` entry covering dense weights and peak working memory, matching model SHA-256, context, and prefill chunk. The worker registers both `qwen` and `qwen-embedding` roles before admission, loads chat first, then preloads embeddings. Embedding weights are not reclaimable expert cache. A failed embedding startup remains visible through role readiness without corrupting chat state.

The Q8 file is about 610 MiB, but runtime memory is larger: local acceptance with an 8192-token context and the synthetic chat fixture observed about 1842 MiB for the worker process on an RTX 5090 Laptop GPU. That is not a production RTX 3090 calibration.

For direct worker launches, set:

```text
AGENTIX_QWEN_EMBED_ENABLE=true
AGENTIX_QWEN_EMBED_PROFILE=<pinned profile JSON path>
AGENTIX_QWEN_EMBED_GGUF=<pinned GGUF path>
AGENTIX_QWEN_EMBED_TOKENIZERS=<tokenizer.json path>:<tokenizer_config.json path>
AGENTIX_QWEN_EMBED_COMPUTE=cuda
```

Existing chat model/tokenizer/shard settings are still required. Optional `AGENTIX_QWEN_EMBED_CHUNK`, `AGENTIX_QWEN_EMBED_QUEUE`, `AGENTIX_QWEN_EMBED_BATCH`, and `AGENTIX_QWEN_EMBED_BATCH_TOKENS` configure the bounded workload. The gateway's `AGENTIX_QWEN_EMBED_MODEL` must match the profile's exact public model ID.

## API and preload verification

After deploying a reviewed configuration, inspect the actual LAN gateway:

```bash
curl --fail-with-body http://ai.lan.disasm.us:11434/v1/embedding-profiles
curl --fail-with-body http://ai.lan.disasm.us:11434/api/embed \
  -H 'Content-Type: application/json' \
  -d '{"model":"Qwen/Qwen3-Embedding-0.6B","input":"Where is model routing implemented?","input_type":"query"}'
```

Require `state: ready` and the expected complete profile. Startup performs preload; an empty-input embedding request or `/api/pull` is not a preload mechanism. `/v1/embeddings` serves OpenAI-shaped results through the same inference path. General requests default to document role. Token-ID inputs, base64 output, request-driven loading/residency, and silent truncation are unsupported. Profile mismatch returns 409; overload returns 503 with Retry-After. Error responses carry a request ID correlated with worker logs.

Bulk batches yield to query requests between inputs; four consecutive queries allow waiting indexing work to progress. Independent queues do not isolate GPU execution from chat, so production mixed-load measurements remain necessary.

## Storage and search migration

Use the exact profile JSON as `EMBED_PROFILE` for the indexer, store-server, and MCP/search clients. Optional `EMBED_MODEL` and `EMBED_DIMENSIONS` overrides must agree with it. The store derives defaults from the profile; clients assert its ID in embedding requests and validate returned identity, dimensions, and normalization. Search and ingestion pin their expected embedding profile to the opened store, so changing a configuration file cannot silently mix newly generated vectors with an older live store handle.

Create a separate LanceDB directory. The first writer establishes an atomic `.agentix-store-identity.json` under the writer lock; every table access checks it. Vector and ingestion-metadata tables also record the complete profile. A different query instruction, tokenizer, artifact, or dimension requires a distinct profile and store. Equal dimensions alone are insufficient.

For a shadow store-server configure a new `services.agentix.storage.dataDir` and, if needed, a separate port; set `storage.embedProfile` to the same JSON, `storage.embedModel` to `Qwen/Qwen3-Embedding-0.6B`, and `storage.embedDimensions` to 1024. Keep its access policy consistent with existing deployment requirements. Reingest code, documents, issues, pull requests, and both comment collections. Preserve the old index and client configuration.

Drain writers before switching every reader/writer to the new store/profile, verify handshakes, then resume. Rollback restores the old store and old query profile together. Missing profile metadata identifies a legacy store; it is never automatically upgraded or relabeled as Qwen data.

## Llama compatibility

Keep llama enabled while validating the new index. `services.agentix.daemon.embeddingModels` lists allowed legacy embedding identities, including Jina by default; preloaded llama models are also recognized. Unknown embedding IDs return a local 404 and never select a cloud provider.

Disabling llama is a later deployment decision. The gateway preserves Qwen chat, embeddings, and `/v1/models` discovery without its socket. Unsupported legacy management and Responses routes return explicit 501 errors; known llama-only model requests return 503. Responses JSON-schema/grammar support and other model clients must be inventoried before retirement. Whisper remains separate.

See [the feature validation procedure](../specs/040-qwen-embeddings/quickstart.md), [evidence](../specs/040-qwen-embeddings/validation/README.md), and [retirement contract](../specs/040-qwen-embeddings/contracts/retirement.md). Numerical parity and a smoke search do not replace a representative retrieval baseline or production-model concurrency acceptance.
