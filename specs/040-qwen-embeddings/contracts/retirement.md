# Llama Retirement and Compatibility Contract

Removing the running service is conditional. Deleting the backend crate or removing all optional llama support is outside this feature.

| Surface | Current dependency | Retirement requirement |
|---|---|---|
| `/v1/chat/completions` configured chat model | Qwen | Existing streaming/nonstreaming behavior passes unchanged |
| Chat for other local models | Llama | Inventory configured clients; retain llama if still needed |
| `/v1/embeddings`, `/api/embed` | Llama | Both Qwen adapters pass complete-profile and numerical gates |
| `/v1/responses` | Llama | Inventory usage, including JSON-schema/grammar behavior; retain llama until required replacement is tested |
| `/v1/models`, `/api/tags` | Aggregation/llama | List configured local capabilities accurately with llama absent; model-list clients have a tested supported path |
| `/api/pull`, `/api/delete`, `/api/show` | Llama proxy | Confirm actual supported behavior and users; remove indexer dependency, return documented local unsupported error if unused |
| `/api/ps` or other readiness probes in clients | Not a guaranteed gateway capability | Replace with embedding profile readiness; no dependency on an assumed endpoint |
| `/v1/audio/transcriptions` | Whisper | Unchanged; keep whisper service and routing |
| Store-server and MCP search | Embedding client/profile and store | Same-profile end-to-end tests across local/remote clients |

For llama-disabled deployments, unsupported legacy routes return 501 with `backend_capability_unavailable`, and known llama-only model requests return a local 503 `backend_unavailable`. Unknown models remain 404. No requests attempt a missing socket, recursively call the gateway, or infer a cloud backend. Existing supported routes must not silently return successful empty results.

## Nix configuration design

- Embedding support is disabled by default; when enabled, configure pinned model/tokenizer paths, public identity, profile, context/chunk limits, queue limits, and CUDA admission plan.
- Keep current chat settings intact. Add `qwen-embedding` to coordinator expected roles only when enabled, and validate dense plan shape/checksums against effective configuration.
- Startup verifies artifacts, reserves memory, and preloads; no request-controlled artifact fetch. Surface role-specific readiness/failure.
- Make daemon socket dependencies conditional on actual enabled workers. `llama.enable=false` must remove its systemd wants/after dependency and avoid readiness checks against it.
- Keep the exact option/environment names synchronized with Nix documentation during implementation; the semantic requirements here take precedence over naming.

## Retirement evidence bundle

Record build revision, model/tokenizer/profile hashes, Nix configuration, hardware, parity vectors/report, retrieval judgments/results, mixed-load measurements, two-hour soak metrics, endpoint/client inventory, separate-store checksums/counts, cutover checklist, and rollback rehearsal.

All SC-001–006 gates must pass. If the old baseline cannot be reproduced or a used Responses capability has no replacement, keep llama running and report that narrower outcome. No automatic approval or deployment is implied by successful tests.

## Cutover and rollback

1. Keep legacy services and store available while building/evaluating the new store at a separate path; use a separate store-server address only if required for shadow readers.
2. Verify every collection, profile, and client build. Stop/drain ingestion writers. Switch all reader/writer configuration to the same new store/profile; verify handshakes and resume.
3. Rehearse rollback to retained old configuration and index, including reversing query preparation. Reapply the new configuration and repeat smoke checks.
4. Only after endpoint acceptance with llama stopped, prepare the deployment configuration disabling it. Observe real traffic and retain rollback assets.
5. On failure, drain writers, restore the matching old service/client/store configuration, verify handshakes, and resume. Never relabel vectors, mix profiles, or delete rollback data as part of this feature.
