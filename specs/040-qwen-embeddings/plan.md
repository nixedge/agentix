# Implementation Plan: Qwen Embeddings and Llama Retirement

**Branch**: `040-qwen-embeddings` | **Date**: 2026-12-18 | **Spec**: [spec.md](spec.md)

## Summary

Extend the existing Qwen worker with a separately owned dense Qwen3 embedding runtime. Add a normalized-hidden-state forward path to vendored RustingStrata, expose bounded embedding endpoints through the existing gateway, and migrate search to a new profile-verified store. Preserve the current chat model and optional llama backend. Disable llama only after numerical, retrieval, concurrency, resource, migration, and endpoint gates pass.

The planning stage is complete and implementation is authorized. Progress is tracked in tasks.md; local acceptance evidence belongs in validation/. Production deployment and service retirement remain gated separately.

## Technical Context

**Language/Version**: Rust 2021 workspace toolchain via Nix/fenix; existing RustingStrata toolchain requirements retained.
**Primary Dependencies**: Vendored RustingStrata 1.2.1 at upstream `9dd6340d25c7c6770f7918134a27984cf20d7ce3`, CUDA kernels, tokenizers, Tokio/Axum, agentix-gpu, API/router libraries.
**Storage**: LanceDB 0.40.0; separate store directory and complete profile metadata.
**Testing**: Cargo tests, generated quantized GGUF fixture under 50 MB, pinned real-model acceptance outside ordinary CI, Nix builds.
**Target Platform**: Linux CPU correctness and Linux/CUDA on kursk's RTX 3090.
**Project Type**: Existing Rust libraries, Unix-socket worker, HTTP gateway.
**Performance Goals**: Spec SC-003 on a frozen mixed-load workload; bounded queues and no sustained resource leak.
**Constraints**: No cloud fallback, chat tokenizer reuse, mixed vectors, async inference blocking, second public listener, or implicit production download.
**Scale/Scope**: One chat model plus one embedding model; six storage collections and existing local/remote indexing and MCP clients.

## Constitution Check

Pre-research and post-design checks pass by design; implementation evidence remains required.

| Principle | Design response |
|---|---|
| Library first | Forward pass, preparation, and ownership in libraries; worker binds UDS. No new crate. |
| Local first | Exact role/model routing; no cloud inference from a model-name typo. |
| Reproducibility | Nix pins artifacts, fixtures, dependencies, and reference tooling. |
| Isolation | No jail mounts, credentials, or permission changes. |
| Layered contracts | Types in agentix-api; selection in agentix-router; daemon wires handlers. |
| Testing | Real LanceDB integration and sub-50-MB fixture; real model checks separately gated. |
| Async execution | Dedicated owner threads retain native resource lifetimes and serialize state. |
| Agent state machine | No agent-loop changes; role lifecycle explicitly modeled. |
| Quality | Formatting, strict clippy, workspace tests, affected Nix builds, and CI remain gates. |

No constitution exceptions are proposed.

## Project Structure

```text
specs/040-qwen-embeddings/
  spec.md
  plan.md
  research.md
  data-model.md
  quickstart.md
  checklists/requirements.md
  contracts/embeddings.md
  contracts/retirement.md

patches/rusting-strata/       # CPU/CUDA hidden forward API and provenance
agentix-qwen/src/             # profile, tokenizer, owner-thread engine
agentix-qwen-worker/src/      # role startup, handlers, queue/admission, readiness
agentix-api/src/              # shared request/profile/capability contracts
agentix-router/src/           # explicit embedding selection
agentix-daemon/src/gateway/   # adapters and backend errors
agentix-gpu/src/              # dense admission and multi-role tests
agentix-store/src/            # metadata and remote validation
agentix-indexer/src/          # document role, readiness, handshake
agentix-search/src/           # query role and handshake
agentix-mcp-server/src/       # query profile pinned to the opened store
nix/                         # pinned artifacts and small fixture
flake/nixosModules/          # opt-in role configuration and memory plans
```

Reuse existing crates and checked-in dependency source. Preserve the expert-cache modifications. Do not depend on unmerged 020 work or modify archived worktrees.

## Phase 0 — Research

See [research.md](research.md). The engine supports dense qwen3, but the worker only admits its current qwen4exp chat model. Existing hidden accessors return the state before final learned normalization. Exact tokenizer postprocessing must be captured in pinned golden inputs; pooling metadata does not prescribe EOS insertion.

## Phase 1 — Contracts and State

See [data-model.md](data-model.md), [embedding API](contracts/embeddings.md), and [retirement contract](contracts/retirement.md). Establish complete profile identity before indexing. Wire additions are additive; stricter storage compatibility is a versioned capability. Missing metadata receives explicit legacy handling, never automatic Qwen compatibility.

## Implementation Sequence for the Later Tasks Stage

1. **Artifacts and numerical foundation — FR-001–004.** Pin official Q8 GGUF and checkpoint tokenizer; capture reference tokens and vectors. Extend the existing Rust fixture generator with a nontrivial dense qwen3 model. Add CPU/CUDA prefill returning final learned-normalized hidden state without lm_head. Preserve generation APIs and within-document attention state. Verify tied weights, padding, chunking, and reset. Update vendor provenance.
2. **Role and budgets — FR-002,006,007,012.** Add a second owner thread, tokenizer, state, queue, and cancellation. Reserve dense weights plus peak attention/prefill separately from reclaimable expert cache. Use coordinator role `qwen-embedding` in the same process; configure expected roles consistently. Test reconciliation, partial startup, coordinator restart, lease release, and chat-first admission. Prioritize query embeddings between documents, bounding the longest nonpreemptible input. Separate threads do not guarantee GPU isolation.
3. **API and routing — FR-005–008.** Add shared types, exact identity routing, both embedding adapters, readiness, limits, and typed errors. Keep deterministic preparation in one library function called by the engine; clients send roles and unformatted text. Preserve socket cleanup and cancellation. Add opt-in Nix configuration and startup preload with visible failure reasons.
4. **Storage and clients — FR-009,010.** Add complete metadata locally and in remote handshakes. Update ingestion, search, and MCP callers together. Replace empty-string readiness and automatic pull with capabilities/readiness. Test every open/query/write path, including same-dimensional mismatch. Build a separate store containing all collections and prove rollback.
5. **Acceptance and retirement — FR-011,013.** Execute quickstart acceptance through ai.lan.disasm.us. Freeze baselines before tuning. Audit all llama-dependent routes. Keep llama enabled if any mandatory gate fails. If deployed clients require unsupported Responses/grammar behavior, retain llama and scope that adapter separately rather than silently weakening its contract. After all gates pass, prepare the operator-reviewed configuration disabling the service and verify the workload. Keep the optional backend for compatibility.

Each step requires its predecessor's evidence. This sequence does not replace the later dependency-ordered tasks.md.

## Verification Strategy

- Numerical: independent expected values, nonuniform RMSNorm weights, same-token/same-artifact CPU/CUDA/reference parity, last-token pooling, slice-before-normalize, no vocabulary head.
- Lifecycle: independent/batched/reordered inputs, chunk boundaries, cancellation, unload/failure/drop, isolated queues, GPU lease accounting.
- API: real worker/gateway UDS integration, both wire formats, limits, exact routing, overload, response cancellation, readiness, and llama-disabled errors.
- Storage: real LanceDB, complete-profile and legacy compatibility, all collections, remote handshake, cutover and rollback.
- Acceptance: SC-001–006 with machine-readable results, exact artifacts, workload, hardware, and build revision. Model family alone establishes no retrieval advantage.
- Merge: `nix develop --command cargo fmt --all --check`, strict workspace clippy, workspace tests, affected Nix builds, and CI. Existing failures do not waive gates.

## Rollout and Risk

Opt in with llama available. Warm both roles and verify admission. Build a separate store and shadow queries. Cut over all readers/writers under one profile, retaining the old store. Prove the llama-disabled endpoint inventory, then disable the service by configuration. Roll back both store/client profile and service configuration together.

Primary risks are numerical mistakes, GPU contention and underbudgeted allocations, inadequate retrieval baselines, and hidden llama-dependent routes. Each is an explicit gate. Training, Qwen4 research, arbitrary model management, and deleting the llama crate are outside this plan.
