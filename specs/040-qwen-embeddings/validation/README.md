# Local Validation Evidence

Validation performed 2026-12-18 on master base `096a75f`, feature `040-qwen-embeddings`. Implementation is committed as `ab2ebce`; approved workspace-test cleanup is `b9ee92f`. Completed local checks and outstanding acceptance gates are distinguished below. No production service or index has been changed.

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
- Final Nix builds pass: agentix-qwen-worker, agentix-qwen (including fixture tests), agentix-gpu-coordinator (including tests), agentix-daemon, agentix-indexer, agentix-mcp-server, agentix-store-server and checks.x86_64-linux.qwen-embedding-config. `packages.json` records the final output paths. The pinned model/profile/fixture builds also pass. No remote CI workflow is defined in this checkout.

## Actual ingestion and search

The isolated corpus contains copies of the router, embedding artifact loader and API documentation. A fresh `lance-qwen-v2` directory was populated through the real loopback gateway and CUDA worker: 22 code chunks and eight document chunks. A second documentation ingestion skipped unchanged content. `ingest-code.txt`, `ingest-docs.txt`, `search-routing.txt` and `search-artifacts.txt` capture the local CLI results.

A separate loopback store-server at port 18441 serves that same new store. `search-remote.txt` records the remote CLI result. `mcp-remote.jsonl` records the actual MCP initialize and search_code responses over stdio, using remote storage and the same CUDA gateway. The routing query returned `route_embedding` first. A client with the same 1024 dimensions but a changed query instruction was rejected before search (`profile-mismatch.txt`); the directory identity checksum was unchanged afterward.

This is a functional smoke test, not a retrieval benchmark. All-six-collection metadata, incompatible clients and separate legacy-store rollback are covered by the real LanceDB integration test; this small corpus contains code and documents, not actual GitHub content. Production cutover and corpus migration remain unperformed.

During the sustained workload, a separate 20-request bulk burst admitted eight requests and rejected twelve with `503 embedding_busy` and `Retry-After: 1` (`overload.json`). Every admitted request completed and the ordinary query/document workload continued.

### Published Rust crate indexing

On 2026-12-19 UTC, the final Nix-built indexer downloaded and indexed the Cargo.lock versions of three actual crates into a separate fresh local Qwen store: bytes 1.12.1 (34 files, 604 chunks), smallvec 1.15.2 (six files, 267 chunks), and slab 0.4.12 (seven files, 146 chunks). All 1,017 chunks used the pinned real CUDA embedding model through the loopback gateway, with llama disabled and both worker roles admitted by the GPU coordinator. Repeating slab ingestion recognized its completion marker and skipped reindexing.

Scoped hybrid searches through the Nix-built MCP binary's CLI returned byte-buffer splitting tests and Bytes documentation, SmallVec's inline/spill documentation, and Slab::vacant_entry respectively. These are three manually inspected functional queries, not a measured retrieval benchmark or a test of the installed production MCP connection. `crates/` preserves the ingestion, inventory, search, and final readiness evidence.

Thirteen one-token chat requests completed in the same CUDA worker during the crate ingestion interval (`crates/concurrent-fixture-chat.json`). This exercises both execution paths making progress together with actual embedding work and GPU admission. Chat uses the synthetic fixture, so it cannot establish full production-chat coexistence. Both roles keep separate state, threads, and request admission; GPU capacity and correct memory plans remain prerequisites. The embedding role ended ready with all nine request slots available. Test-owned worker, gateway, and coordinator processes were stopped afterward; production was unchanged.

A separate CPU fixture worker was launched with a deliberate embedding-tokenizer checksum mismatch. Its embedding role reported `failed`, embedding requests returned `503 model_not_ready`, and chat still returned 200 (`startup-failure.json`). The failure log identified the checksum mismatch; no embedding GPU allocation was attempted.

## Sustained local workload

The local gateway is bound to 127.0.0.1:18440 with llama disabled. The worker uses the real CUDA Qwen3 embedding model and a synthetic CUDA chat fixture, both admitted through the real GPU coordinator. The two-hour workload uses both embedding adapters, concurrent query/document requests, explicit profile failures, cancellation, and streaming chat disconnects. It records worker/gateway/coordinator descriptor counts and host RSS in `soak/resources.jsonl`; the NVIDIA process-memory monitor records `soak/gpu-memory.csv`. Raw live logs are intentionally untracked.

The run began before final store/client hardening and gateway malformed-JSON error formatting; its embedding inference and scheduler are unchanged. Those later storage/client paths were checked separately by workspace tests and the actual ingestion/MCP smoke above. `soak/runtime-binaries.sha256` records the live executable identities before shutdown.

At approximately 100 minutes, the eight original numerical cases were submitted through the live HTTP gateway. All profile IDs and prepared token counts matched; every returned float matched the original CUDA output exactly (maximum absolute difference zero, cosine 1). `soak/live-parity.jsonl` records this cross-request-state check after sustained load. The independent llama.cpp comparison remains the separate numerical correctness gate above.

This workload is **not** the production chat model's latency benchmark. The GPU plan in soak/gpu-plans.json is a conservative local test plan with zero resident credit; it is not a calibrated production recommendation. NVIDIA CSV timestamps use the host tool's local clock (UTC−05); resource JSONL times are elapsed seconds. GPU memory sampling began after the initial warmup.

The soak **passed** after 7202 seconds and 28,341 rounds. Query p95 was 0.05875 seconds on this local workload. Three runner requests received the expected busy response during the separate overload burst. Initial and drained descriptor counts were identical: worker 45, gateway 12, coordinator 5 (`soak/summary.json`). NVIDIA worker allocation remained 1842 MiB in the sampled sustained workload. Host RSS declined under compiler/cache pressure; this is not a claimed memory-efficiency improvement.

After the run, readiness was still `ready` with all nine request slots available (`drained-profile.json`). Graceful worker shutdown released both role reservations to zero (`metrics-released.prom`), and NVIDIA no longer listed that worker (`gpu-released.csv`). The test gateway, coordinator and memory monitor were stopped as well. Only explicitly launched local test processes were stopped.

## Cached real-chat coexistence check

The Nix-built worker and coordinator were also launched with the existing two-shard 83.6-GB IQ3S chat model, 128 chat context, 64-token chat prefill, a 512-MiB expert ceiling, and the actual Qwen embedding model. Chat shard hashes were verified before loading. Both model roles became ready and the first chat inference generated one token.

The first attempt was stopped at its configured 65°C guard after 82 seconds, with 27,230,576 KiB host memory available. This is a thermal-limit stop, not a successful full coexistence check. The concurrent and after-embedding chat steps remain unverified in that attempt. `real-chat/attempt-65c/` preserves the cutoff and resource evidence. Cleanup stopped its own worker/coordinator, and NVIDIA showed no remaining compute process. Any retry must record its thermal bound separately; the 120-second and 8-GiB limits remain unchanged.

## Gates still requiring evidence

- Completion of the bounded cached real-chat coexistence test after its thermal-limit stop.
- A valid frozen legacy retrieval baseline and at least 50 representative held-out judged queries, including actual GitHub content. The numerical cases are not that dataset.
- Production-model mixed-load measurements on the target RTX 3090 and an actual deployed client inventory, especially Responses/grammar and Ollama management usage.

Keep llama available and preserve the legacy index until every retirement gate has evidence. Do not relabel existing vectors or enable retirement merely because the local API tests pass.

| Criterion | Evidence and remaining scope |
|---|---|
| SC-001 numerical correctness | Pass locally: fixture CPU/CUDA checks, eight independent Q8 reference comparisons, exact live-worker repeat after sustained load. |
| SC-002 retrieval non-regression | Unmeasured: a frozen representative 50-query judged set and working legacy baseline are unavailable. |
| SC-003 target mixed-load performance | Open: requires the actual chat model and fixed workload on the RTX 3090. Local fixture-chat latency cannot satisfy this gate. |
| SC-004 sustained resources | Pass for the local real-embedding/synthetic-chat workload: two hours, stable descriptors/GPU memory, exact post-load vectors, drained slots and released leases. |
| SC-005 migration and rollback | Local/remote contracts cover all six collections and legacy isolation; actual Qwen code/docs ingestion and MCP pass. Actual GitHub corpus migration and coordinated deployment cutover remain open. |
| SC-006 deployed endpoint compatibility | Llama-absent routing/discovery and explicit errors pass locally. Actual deployed client inventory, including Responses/grammar, remains open. |
