# Feature Specification: Qwen Embeddings and Llama Retirement

**Feature Branch**: `040-qwen-embeddings`
**Created**: 2026-12-18
**Status**: Implemented — local embedding checks pass; real-chat and retirement acceptance gates remain open; production unchanged
**Input**: Serve Qwen3 embeddings through the existing Qwen service; retire the llama service if correctness, retrieval quality, and operational checks pass.

## User Scenarios & Testing

### User Story 1 — Reliable local embeddings (Priority: P1)

As an operator, I can preload a pinned embedding model and obtain correct vectors without starting llama or disturbing the existing chat model.

**Why this priority**: Embedding failures currently block semantic code search.

**Independent Test**: Start the Qwen worker with its embedding role enabled and llama disabled, submit single and batched inputs, and compare vectors with a trusted reference.

**Acceptance Scenarios**:

1. **Given** verified model artifacts, **when** startup completes, **then** readiness identifies the loaded embedding profile and an embedding request returns finite unit vectors in input order.
2. **Given** two independent documents, **when** each is embedded alone or in a batch, **then** their vectors agree within numerical tolerance regardless of preceding requests.
3. **Given** chat is running, **when** indexing submits a bounded batch, **then** chat remains usable within the concurrency acceptance budget.

### User Story 2 — Search migration without mixed vectors (Priority: P2)

As a search user, I can search a newly built Qwen index with matching query preparation and roll back to the previous index.

**Independent Test**: Ingest a fixed corpus into a separate store, query it through the actual MCP/search path, reject a mismatched profile, then switch back to the old store.

**Acceptance Scenarios**:

1. **Given** a document and a search query, **when** they are embedded, **then** only the query receives the configured instruction.
2. **Given** an existing Jina store, **when** a Qwen client attempts to use it, **then** the mismatch is rejected before vector writes or vector search.
3. **Given** a completed shadow index, **when** the operator switches all readers and writers to its profile, **then** code, documents, and GitHub search use that profile consistently.

### User Story 3 — Retire the llama service safely (Priority: P3)

As an operator, I can disable llama after confirming that the deployed workload no longer requires it.

**Independent Test**: Run the deployed endpoint inventory with llama stopped, verify supported routes and explicit errors, then restore the previous configuration and store.

**Acceptance Scenarios**:

1. **Given** the configured chat and embedding models, **when** llama is disabled, **then** supported chat and embedding requests still succeed without contacting its socket.
2. **Given** clients of Responses or Ollama management APIs, **when** retirement is evaluated, **then** each used behavior has a tested replacement or an explicitly reviewed retirement decision.

### Edge Cases

- Empty strings, empty batches, oversized bodies, token limits after special-token processing, unsupported dimensions, unknown model IDs, invalid UTF-8/JSON, and zero/nonfinite vector norms.
- Cancellation while queued, during chunked prefill, and after inference; cancellation of one request must not poison the next.
- Model/tokenizer checksum mismatch, insufficient GPU admission, chat already occupying memory, backend failure, and restart during indexing.
- Equal vector dimensions with different model, tokenizer, pooling, normalization, or query instruction.
- Bulk indexing alongside interactive query embeddings and chat; no unbounded queues or retained per-document attention state.

## Requirements

### Functional Requirements

- **FR-001**: Serve the pinned Qwen3-Embedding-0.6B model through the existing Qwen worker and gateway, without a second public inference listener or a cloud fallback.
- **FR-002**: Preserve the current chat model, tokenizer, and generation behavior. The embedding model has independent weights, tokenizer, inference state, bounded queue, and readiness.
- **FR-003**: Match the reference model's tokenization, final learned normalization, last-valid-token pooling, dimension selection, and L2 normalization. Never infer EOS insertion solely from pooling metadata.
- **FR-004**: Retain attention state across chunks of one input and clear it between independent inputs. Embeddings must not require vocabulary-logit projection or token sampling.
- **FR-005**: Accept document and query roles explicitly. Documents remain raw; queries receive exactly one configured instruction. Generic requests default to document semantics.
- **FR-006**: Expose model readiness, immutable profile identity, typed failures, and request/token counts. Indexer readiness must not depend on empty-input probes or implicit downloads.
- **FR-007**: Bound request bytes, input tokens, batch size, total batch tokens, queue depth, and GPU admission. Cancellation and overload must release resources and leave subsequent requests usable.
- **FR-008**: Route configured embedding identities explicitly in the routing library. Unknown identities must not trigger arbitrary model downloads or provider/cloud inference.
- **FR-009**: Require identical embedding profiles at storage, indexing, and query boundaries, including equal-dimensional incompatibilities. Legacy stores remain readable only under their legacy profile.
- **FR-010**: Build new vectors in a separate store; support coordinated reader/writer cutover and rollback across every indexed collection without modifying the old store.
- **FR-011**: Keep embedding support opt-in initially. Support llama-disabled operation only after the deployed endpoint inventory and all acceptance gates pass. Keep llama compatibility available for deployments that need other models.
- **FR-012**: Account for embedding weights and peak working memory through the GPU coordinator; do not classify dense embedding weights as reclaimable expert cache or evict active chat state to admit an embedding.
- **FR-013**: Record numerical, retrieval, resource, and endpoint acceptance results before recommending retirement. Higher file-descriptor limits alone are not evidence that socket/resource leaks are fixed.

### Key Entities

- **Embedding profile**: Complete immutable identity of the vector-producing pipeline, including artifacts, dimensions, preparation, pooling, and normalization.
- **Embedding request**: Ordered inputs, explicit role, requested model and dimensions, cancellation, and bounded resource budget.
- **Model role**: Independently owned chat or embedding runtime with readiness, queue, and memory lease.
- **Index generation**: A separate store built under one profile and corpus revision, with cutover and rollback records.

## Success Criteria

- **SC-001**: On fixed inputs, same-artifact Q8 reference and worker outputs achieve cosine similarity at least 0.999 on every case; shape, finite values, unit norm, and batch independence also pass.
- **SC-002**: On a held-out, versioned set of at least 50 representative code/document/GitHub queries, hybrid Recall@10 and nDCG@10 do not fall more than 2 absolute percentage points below a valid frozen current baseline. Report MRR@10 and vector-only results as well. An unavailable baseline blocks a claim of non-regression and the retirement recommendation.
- **SC-003**: On the target RTX 3090, with both models warm and one indexing producer, chat p95 time to first token is at most 1.25 times the chat-only baseline and decode throughput at least 80% of baseline. Interactive embedding p95 is below 20 seconds. Freeze prompts, token counts, corpus, and concurrency in the report.
- **SC-004**: A two-hour mixed-load/cancel/reconnect soak shows no monotonic growth in retained descriptors, queued work, or per-request memory after warmup and drain; no descriptor exhaustion or cross-request state contamination occurs.
- **SC-005**: All six collections migrate to a separate profile-verified index; mismatch rejection, cutover, and rollback pass through real storage/search clients.
- **SC-006**: With llama stopped, every endpoint required by the deployed workload passes its acceptance test; remaining endpoints return the documented local unsupported error. No hidden requests reach the llama socket.

## Assumptions and Scope

- This is inference integration of an existing published model, not training a new model or replacing the working chat model with Qwen3.
- Initial production profile uses 1024 dimensions; an explicit 512-dimensional profile may be enabled only after its own retrieval evaluation. Dimensions are never interchangeable in a store.
- The initial supported deployment is Linux/CUDA on the existing GPU. CPU is a correctness path; other backends require their own parity coverage before being advertised.
- The proposed quality and latency budgets above are acceptance gates, not measured results. Changing them requires a documented decision before rerunning acceptance.
- Implementation and local acceptance are authorized. Production deployment and llama retirement remain separate actions gated by the criteria above.
