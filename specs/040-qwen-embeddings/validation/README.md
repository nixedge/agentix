# Local Validation Evidence

Validation started 2026-12-18 on master base `096a75f`, feature `040-qwen-embeddings`. This report is in progress. No production service or index has been changed.

## Hardware and artifacts

- Local NVIDIA GeForce RTX 5090 Laptop GPU, SM 12.0; CUDA reports 23984 MiB available device capacity. NVIDIA management reports 24463 MiB before the CUDA reservation difference. Driver 595.71.05, CUDA/NVRTC 12.9.
- A compiled CUDA kernel executed successfully and copied the expected value back to the host.
- Model and tokenizer pins are in research.md and nix/qwen-embedding.nix. The actual 639150592-byte Q8 artifact passed its pinned SHA-256 verification through Nix.
- Profile ID: `sha256:a45c4a4bcf1f0fbe5ad74dc2f52b94690bec88babdc96f385789cabe528cf740`; full 1024 dimensions, 8192 prepared-token limit.
- Same-artifact reference uses the independently pinned `llama-cpp-2` / `llama-cpp-sys-2` 0.1.154 from Cargo.lock, CPU inference, last-token pooling. Its code is agentix-llama/examples/embedding-reference.rs; it does not alter the legacy production backend's pooling.

## Numerical results

`cases.json` contains eight cases: Rust code, an instructed query, Nix, prose/newlines, Unicode, special-token-like text, minimal input, and a 505-token repeated-code input crossing the 256-token prefill boundary.

`qwen-cuda.jsonl` records prepared text, exact tokenizer output, vectors, profile, and inference duration. `llama-reference.jsonl` records independent same-GGUF reference vectors and token IDs. `parity.jsonl` records the comparison. All eight token sequences match; every vector has 1024 finite dimensions. Cosine range is **0.9994197685–0.9998539526**, above the agreed 0.999 gate. These cases establish numerical evidence, not retrieval superiority.

The pinned HF tokenizer's TemplateProcessing appends EOS 151643 and its normalizer applies NFC. The initial reference harness omitted that suffix; the check correctly rejected token mismatch. The corrected reference reproduces the verified suffix explicitly. The service relies on the pinned tokenizer's postprocessor and adds no duplicate token.

The synthetic dense Q8 fixture exercises learned nonuniform final RMSNorm weights, tied vocabulary weights, different attention/hidden widths, fresh input state, cancellation, and CUDA chunk sizes 1, 4, and 16. Testing found and fixed a float4 alignment defect in prefill scratch at small chunk sizes. CUDA fixture cosine versus scalar CPU was at least 0.999997; CPU retains a stricter absolute hidden-state check. The original extra GPU absolute-error assertion was inappropriate for activation-quantized prefill; the GPU test now uses the predeclared cosine gate rather than changing the inference algorithm.

## Checks completed so far

- API/profile tests; Qwen CPU inference and tokenizer regressions; worker unit and real-UDS HTTP tests; routing and GPU broker/IPC tests pass.
- Explicit CUDA dense-fixture tests pass.
- Gateway unit/integration tests pass, including no-llama embedding routing/discovery, transient error forwarding, recursion prevention, and disconnected socket cleanup.
- Real LanceDB profile tests pass across all six collections, local/remote access, equal-dimensional mismatch, legacy reopen and rollback isolation.
- Eight indexer ingestion regressions pass locally and remotely. Their document counter now excludes the explicit nonempty legacy readiness probe, preserving the unchanged-file assertions.
- Final `nix develop .#workspace-tests --command cargo test --workspace` passes: 398 passing tests and 14 explicitly ignored across 81 suite results, including doc tests. Live-service tests retain their existing skip behavior; this does not claim a production endpoint inventory.
- Final `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass in that shell. Nix formatting also passes. User-approved test cleanup replaces existing panic-based setup in TTS, daemon, voice and agent tests; six duplicate temporary database constructors now share a `#[cfg(test)]` helper. ffmpeg is available in the development/test shells for the recording regressions.
- Nix builds pass: agentix-qwen-worker, agentix-qwen, agentix-daemon, pinned model/profile/fixture, and checks.x86_64-linux.qwen-embedding-config. Final source changes will be rechecked before completion.

## Actual ingestion and search

The isolated corpus contains copies of the router, embedding artifact loader and API documentation. A fresh `lance-qwen-v2` directory was populated through the real loopback gateway and CUDA worker: 22 code chunks and eight document chunks. A second documentation ingestion skipped unchanged content. `ingest-code.txt`, `ingest-docs.txt`, `search-routing.txt` and `search-artifacts.txt` capture the local CLI results.

A separate loopback store-server at port 18441 serves that same new store. `search-remote.txt` records the remote CLI result. `mcp-remote.jsonl` records the actual MCP initialize and search_code responses over stdio, using remote storage and the same CUDA gateway. The routing query returned `route_embedding` first. A client with the same 1024 dimensions but a changed query instruction was rejected before search (`profile-mismatch.txt`); the directory identity checksum was unchanged afterward.

This is a functional smoke test, not a retrieval benchmark. All-six-collection metadata, incompatible clients and separate legacy-store rollback are covered by the real LanceDB integration test; this small corpus contains code and documents, not actual GitHub content. Production cutover and corpus migration remain unperformed.

During the sustained workload, a separate 20-request bulk burst admitted eight requests and rejected twelve with `503 embedding_busy` and `Retry-After: 1` (`overload.json`). Every admitted request completed and the ordinary query/document workload continued.

## Sustained local workload

The local gateway is bound to 127.0.0.1:18440 with llama disabled. The worker uses the real CUDA Qwen3 embedding model and a synthetic CUDA chat fixture, both admitted through the real GPU coordinator. The two-hour workload uses both embedding adapters, concurrent query/document requests, explicit profile failures, cancellation, and streaming chat disconnects. It records worker/gateway/coordinator descriptor counts and host RSS in `soak/resources.jsonl`; the NVIDIA process-memory monitor records `soak/gpu-memory.csv`. Raw live logs are intentionally untracked.

This workload is **not** the production chat model's latency benchmark. The GPU plan in soak/gpu-plans.json is a conservative local test plan with zero resident credit; it is not a calibrated production recommendation. NVIDIA CSV timestamps use the host tool's local clock (UTC−05); resource JSONL times are elapsed seconds. GPU memory sampling began after the initial warmup.

The soak is still running; no sustained-load pass is claimed yet.

## Gates still requiring evidence

- Complete affected Nix builds and final review.
- Completion and review of the two-hour resource soak, including drained queues and shutdown lease release.
- A valid frozen legacy retrieval baseline and at least 50 representative held-out judged queries, including actual GitHub content. The numerical cases are not that dataset.
- Production-model mixed-load measurements on the target RTX 3090 and an actual deployed client inventory, especially Responses/grammar and Ollama management usage.

Keep llama available and preserve the legacy index until every retirement gate has evidence. Do not relabel existing vectors or enable retirement merely because the local API tests pass.
