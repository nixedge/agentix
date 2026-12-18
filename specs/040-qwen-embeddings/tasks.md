# Tasks: Qwen Embeddings and Llama Retirement

Input: spec.md, plan.md, research.md, data-model.md, contracts/. Implementation authorized 2026-12-18; local CUDA execution verified on RTX 5090 Laptop GPU (SM 12.0, 23984 MiB). Production remains unchanged. Tests required by the constitution and numerical risk are mandatory.

## Foundation

- [x] T001 Add canonical profile, request-role, capability and vector-validation contracts in agentix-api/src/embeddings.rs with fixed identity/mismatch tests.
- [x] T002 Pin production model/tokenizer and reference tooling in nix/; add a nonzero quantized dense Qwen3 fixture under 50 MB in nix/fixtures/ and its Nix output.

## US1 — Reliable local embeddings

- [x] T003 Add CPU learned-normalized hidden forward path without vocabulary projection in patches/rusting-strata/src/model.rs; preserve generation behavior.
- [x] T004 Add CUDA hidden prefill path in patches/rusting-strata/src/gpu_model/ with chunk/reset parity; update vendor provenance.
- [x] T005 Add independently owned embedding tokenizer/engine and preparation/normalization in agentix-qwen/src/; cover state reset, cancellation and numerical parity.
- [x] T006 Add dense model leases and same-process second-role reconciliation in agentix-gpu/ and agentix-qwen-worker/src/gpu.rs.
- [x] T007 Add bounded scheduling, both embedding endpoints, readiness, limits and typed errors in agentix-qwen-worker/src/; test via real Unix-socket worker.
- [x] T008 Add explicit identity routing in agentix-router/ and gateway forwarding/discovery in agentix-daemon/src/gateway/; exercise llama-absent behavior and disconnect cleanup.
- [x] T009 Add opt-in model paths, limits, preload and GPU-role configuration in flake/nixosModules/agentix.nix and Nix packages.
- [x] T010 Run small-fixture CPU/CUDA tests and pinned real-Q8 reference parity locally; archive token IDs, vectors and numerical results under this spec's validation/.

## US2 — Profile-safe search migration

- [x] T011 Extend local table metadata and remote handshake in agentix-store/src/ with complete profiles and explicit legacy handling; use real LanceDB mismatch tests.
- [x] T012 Update agentix-indexer/src/ingest/embed.rs and agentix-search/src/embed.rs for raw document/query roles, mandatory configured profile assertion, readiness and strict response validation.
- [ ] T013 Exercise local/remote indexing and MCP search against a separate store, all six collections, same-dimensional mismatch, coordinated cutover and rollback.
  Local and remote code/docs ingestion, actual MCP stdio, same-dimensional rejection and all-six-collection LanceDB contract/legacy rollback tests pass. Actual GitHub corpus migration and coordinated deployment cutover remain open.
- [ ] T014 Freeze held-out corpus/judgments and a valid current baseline; measure retrieval criteria without tuning on held-out results. Record unavailable baseline as blocked evidence, not success.
  Quality evidence is unavailable: the archived set has only 16 code queries, with no frozen representative 50-query code/docs/GitHub baseline. SC-002 remains unmeasured.

## US3 — Conditional retirement

- [ ] T015 Audit deployed client/endpoint usage and implement explicit llama-disabled errors/discovery in gateway and Nix conditional dependencies; keep Responses/grammar compatibility or retain llama.
  Explicit errors, discovery, routing and conditional dependencies are implemented and tested. Actual deployed client inventory remains open; keep llama available.
- [ ] T016 Measure local chat/embedding mixed-load and run cancellation/reconnect resource soak; retain separate RTX 3090 acceptance gate for production-specific performance.
  Local real-embedding/synthetic-chat two-hour soak passes with stable descriptors, GPU memory, exact repeated vectors, drained queues and released leases. The cached real-chat model and embeddings loaded together and chat returned OK, but the 65°C guard stopped the full coexistence check. Target RTX 3090 performance remains open.
- [ ] T017 Document migration/configuration and rollback; prepare conditional service-disable configuration only after all acceptance gates pass. Do not deploy.
  Operator instructions and rollback procedure are written. Service-disable configuration remains deferred until retirement gates pass.

## Completion

- [x] T018 Run formatting, strict workspace clippy, workspace tests, affected Nix builds and CI as applicable; record exact commands/results and remaining gates in validation/.
- [x] T019 Review requirement-to-task coverage and final diff; update spec status and operator instructions with actual measured outcomes.

Dependencies: T001/T002 precede contracts/fixture use; T003 precedes T004/T005; T005/T006 precede T007; T001/T007 precede T008/T009; T002–T009 precede T010. T001 precedes T011; T007/T011 precede T012/T013; T013 precedes T014. T008/T009 precede T015; T010/T013 precede T016; T014–T016 gate T017. T018/T019 verify the integrated result. No task authorizes subagent delegation or production deployment.
