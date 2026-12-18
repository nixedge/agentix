# Validation and Rollout Procedure

The endpoints and options below are implemented on this feature branch. Local validation uses an isolated loopback gateway and separate stores; production deployment remains a separate operator action. See [validation/README.md](validation/README.md) for measured results and outstanding retirement gates.

## 1. Reproducible development checks

Use the feature worktree and the project dev shell:

```bash
cd /home/sam/home/agentix/040-qwen-embeddings
nix develop .#workspace-tests --command cargo fmt --all --check
nix develop .#workspace-tests --command cargo test -p agentix-qwen -p agentix-qwen-worker -p agentix-router -p agentix-api -p agentix-gpu -p agentix-store -p agentix-search -p agentix-indexer -p agentix-daemon
nix develop .#workspace-tests --command cargo clippy --workspace --all-targets -- -D warnings
nix develop .#workspace-tests --command cargo test --workspace
```

Run the affected Nix package builds, including the worker and gateway, and `nix build .#checks.x86_64-linux.qwen-embedding-config`. The nonzero quantized fixture is available as `.#qwen-embedding-fixture`; normal CI uses this fixture under 50 MB rather than the production model. See [agentix-qwen/EMBEDDINGS.md](../../agentix-qwen/EMBEDDINGS.md) for the configuration and numerical reproduction commands.

## 2. Establish numerical correctness

Fetch the pinned artifacts from research.md through Nix and verify their bytes. Pin the reference llama.cpp revision and configuration in the test/report artifacts. Capture official checkpoint token IDs and reference vectors with documented tooling. Use the same quantized GGUF for the strict worker-versus-reference comparison.

Golden cases must include ASCII code, Rust/Nix syntax, prose, Unicode, newlines, special-token-like text, query preparation, document preparation, shortest valid input, and token/chunk boundaries. Include nonuniform learned final normalization weights in the small fixture. Verify exact token IDs first; compare hidden-state and final-vector boundaries independently.

For each case record model/tokenizer/profile hashes, full vector, dimension, norm, backend, and cosine similarity. Require every same-artifact comparison to reach 0.999, norm error at most 1e-5, finite values, and correct dimensions. Verify solo versus batch, shuffled batches, repeated requests, cancellations, and CPU/CUDA agreement. Test configured 512-dimensional output only as a distinct profile, taking the prefix before normalization.

Confirm the embedding operation does not run vocabulary projection and that generation outputs remain covered by existing chat regression tests. An independent reference must establish expected behavior; tests that only compare two wrappers around the same new implementation are insufficient.

## 3. Enable and preload on the target

Keep llama enabled initially. Configure the optional Qwen embedding role with pinned paths, full profile, explicit limits, and its dense GPU plan. Preserve current chat settings. Ensure coordinator expected roles include `qwen-embedding`. Rebuild/restart only through the operator's normal deployment workflow after implementation review.

Startup must verify, reserve, load, and expose role-specific readiness. Validate through the actual gateway, not localhost:

```bash
curl --fail-with-body http://ai.lan.disasm.us:11434/v1/embedding-profiles
curl --fail-with-body http://ai.lan.disasm.us:11434/v1/embeddings \
  -H 'Content-Type: application/json' \
  -d '{"model":"Qwen/Qwen3-Embedding-0.6B","input":["fn parse_config() {}"],"input_type":"document","dimensions":1024}'
curl --fail-with-body http://ai.lan.disasm.us:11434/api/embed \
  -H 'Content-Type: application/json' \
  -d '{"model":"Qwen/Qwen3-Embedding-0.6B","input":"Where is configuration parsed?","input_type":"query"}'
```

Check returned profile and token counts, not merely HTTP 200. Confirm logs identify a single startup load and reuse across requests. Repeat with an incorrect expected profile, unknown model, empty input, oversized input, a full queue, and a client disconnect. Require the documented status/code and successful subsequent requests. Capture server-side causes for failures; a generic Ollama error is insufficient.

## 4. Freeze retrieval baseline and build a shadow store

Preserve the old Jina index and exact query pipeline. Establish a reproducible working baseline before claiming non-regression; if unavailable, report the quality gate blocked. Archived 022 material is reference material, not permission to modify the archive or a sufficient held-out evaluation by itself.

Freeze a corpus revision and at least 50 judged queries spanning code, documentation, and GitHub content, including repository languages and difficult lexical/semantic cases. Separate tuning queries from held-out queries. Record judgments, split, corpus digest, ranking parameters, and reranker configuration. Compare vector-only and unchanged hybrid retrieval using Recall@10, MRR@10, and nDCG@10. Do not tune on held-out results.

Create a separate LanceDB directory. If shadow remote readers need it, use a separate store-server address with existing authentication; the public inference gateway stays the same. Ingest all six collections using the new document role and exact expected profile. Record counts, failures, and source coverage. Verify a same-dimension but different-profile client is rejected, and the old directory remains unchanged.

Run the real local/remote search and MCP path with query role. Require SC-002 before cutover or a retirement recommendation. Evaluate any reduced-dimensional profile independently.

## 5. Mixed-load and resource acceptance

On the RTX 3090, freeze prompt/output lengths and measure warmed chat-only TTFT and decode throughput. Repeat with one sustained bounded indexing producer and interactive embedding queries. Report sample count and p50/p95 latency, tokens/sec, embedding throughput, queue time, and GPU reservations/observed allocation. Check SC-003 without hiding loading time; report cold readiness separately.

Run a two-hour mixed workload with cancellations, streaming disconnects, malformed requests, overload, and reconnects. Track `/proc/<pid>/fd` counts on the host, process memory, GPU memory/reservations, queue depth, and role state for gateway and worker. Compare drained warm steady states at fixed checkpoints. Investigate growth rather than merely raising limits. Exercise coordinator recovery, failed admission, partial startup failure, and restart during ingestion. Verify lease release only after native allocations are freed.

## 6. Cutover, retirement, and rollback

Follow [retirement.md](contracts/retirement.md). Record actual deployed clients for every route, particularly Responses and grammar/schema requests. Keep llama if required behavior has no tested replacement.

Drain writers, switch all readers/writers and store configuration to one profile, verify handshakes, and resume. Rehearse rollback with the old query profile and old store before recommending retirement. With llama stopped, verify chat, both embedding APIs, model discovery, actual Responses/management requirements, Whisper, and end-to-end MCP search. Confirm the gateway makes no llama socket connections or recursive fallback calls.

Record all six success criteria with pass/fail and artifact links. Prepare the service-disable configuration only after every gate passes; deployment remains a separate operator action. Retain old store and configuration for rollback. Do not delete optional llama support or archived worktrees as part of this feature.
