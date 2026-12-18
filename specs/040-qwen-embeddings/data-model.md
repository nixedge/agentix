# Data Model and Ownership

## EmbeddingProfileV1

Canonical, serializable shared contract in `agentix-api`. Profile identity is SHA-256 over a deterministic versioned encoding of all fields below, not arbitrary JSON serialization order. Add fixed canonicalization test vectors.

| Field | Meaning |
|---|---|
| version | Profile format version, initially 1 |
| model_id | Exact configured public ID, initially `Qwen/Qwen3-Embedding-0.6B` |
| checkpoint_revision | Immutable publisher checkpoint revision |
| model_sha256 | Verified GGUF bytes |
| tokenizer_sha256 | Digest of canonical manifest of all tokenizer artifacts and their hashes |
| preparation_version | Encoding, special-token policy, and deterministic query formatter revision |
| pooling | `last_non_padding_after_final_rmsnorm` |
| dimensions | 1024 initially; separately evaluated 512 profile optional |
| normalization | `prefix_then_l2_float32_v1` |
| query_instruction | Exact UTF-8 instruction text |
| max_input_tokens | 8192 initially, including instruction and special tokens |
| overflow | `reject`; no silent truncation |

Do not include runtime backend/hardware in vector identity; numerical acceptance must establish compatibility. Record them in evaluation provenance. Any semantics-changing numerical implementation change requires parity evidence or a new preparation/profile revision.

Initial instruction: `Given a code search query, retrieve relevant code snippets and documentation that answer the query.` This is a proposed fixed task string, not a claimed optimum. Evaluate it on the frozen mixed-domain corpus. Changes create a new profile even if document vectors would be unchanged.

## EmbeddingRequest and Result

- Request: model, ordered nonempty UTF-8 inputs, role (`document` or `query`), optional dimensions, optional expected profile ID, request cancellation/deadline.
- Result: one finite vector per input, input indices, model, profile ID, actual token usage including preparation. Preserve order even when scheduling requests independently.
- Prepare in one engine-library function. Role applies to the entire request; mixed roles require separate requests. No chat template and no heuristic prefix detection.
- First implementation processes inputs sequentially within the embedding owner thread. HTTP batching does not require padded tensor batching. Later batching must preserve last-valid-token semantics.

## ModelRole Lifecycle

`Disabled` or `Validating -> Reserving -> Loading -> Ready -> Draining -> Stopped`; failures enter `Failed { phase, typed_reason }`. Readiness is role-specific. A failed embedder does not corrupt chat state; strict startup mode may fail the process explicitly if required by operator configuration.

The embedding owner thread owns mmap, model, inference state, CUDA objects, and leases with safe drop order. Per-input state transitions are `Queued -> Preparing -> Running -> Completed`, with cancellation/failure transitions that reset state before reuse. Cancellation must retain GPU reservations until native work and cleanup have actually finished.

## GPU Budget

Two logical roles may belong to one verified process. Chat retains its existing model/expert-cache accounting. The embedding lease covers dense weights plus bounded attention/prefill working memory and overhead for configured context/chunk sizes. Peak loading and steady-state allocations are both accounted for. A full dense weight allocation is not reclaimable cache. A role shutdown or failed load releases only its own confirmed resources.

## Store Profile and IndexGeneration

Persist profile ID plus full canonical profile in each vector-bearing table and expose the profile through the store-server info response. Verify tables agree with the store's advertised identity. Validate model/dimensions as structural checks as well as the complete profile ID.

Persist the profile on ingestion metadata as well. The first writer atomically establishes `.agentix-store-identity.json` under the existing directory-wide writer lock after validating every existing table. Check that identity on subsequent table access and before writes. This prevents clients opened concurrently against an empty directory from creating incompatible collections or reusing another profile's ingestion hashes.

Legacy tables without full metadata use an explicit legacy identity and existing model/dimension checks; do not fabricate missing tokenizer/pooling values. Reject Qwen clients against legacy stores. Upgrade legacy metadata only when it can be established from evidence, never by relabeling vectors.

IndexGeneration records store path, profile, corpus revision/digest, build revision, per-collection counts, ingestion errors, evaluation artifact paths, and cutover status. Existing collections are `code_chunks`, `documents`, `github_issues`, `github_prs`, `github_issue_comments`, and `github_pr_comments`.

Lifecycle: `Building -> Validating -> Ready -> Active -> RetainedForRollback`. Failed builds never become active. Stop/drain writers during cutover; switch store endpoint/path and expected profile for all readers/writers, verify handshakes, then resume. Preserve old data and configuration until the retention decision is made separately.
