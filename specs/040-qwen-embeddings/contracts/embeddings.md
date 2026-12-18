# Embedding API Contract

Additive contracts implemented on this feature branch. Existing gateway authentication applies. The worker listens only on its existing Unix socket. See the validation report for completed checks and outstanding deployment gates.

## Routing and model identity

`agentix-router` chooses the Qwen embedding backend for the exact configured model/alias set. The canonical initial ID is `Qwen/Qwen3-Embedding-0.6B`. The gateway must use the same policy for both adapters. Unknown model IDs receive a local 404; legacy known models can still route to llama when enabled. No arbitrary download, cloud fallback, or slash-based provider guessing.

## POST /v1/embeddings

```json
{
  "model": "Qwen/Qwen3-Embedding-0.6B",
  "input": ["fn parse_config() -> Config { ... }"],
  "input_type": "document",
  "dimensions": 1024,
  "encoding_format": "float",
  "expected_profile_id": "sha256:<canonical-profile-digest>"
}
```

`input` accepts a string or string array. Token-ID inputs and base64 output are unsupported initially and return a typed validation error. `input_type` defaults to `document`; search sends `query` explicitly. Profile assertion is optional for general API callers and mandatory for agentix indexing/search. Default dimensions come from the configured profile. Only configured profiles are served; accepting an arbitrary dimension must not bypass store identity.

```json
{
  "object": "list",
  "model": "Qwen/Qwen3-Embedding-0.6B",
  "profile_id": "sha256:<canonical-profile-digest>",
  "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2]}],
  "usage": {"prompt_tokens": 12, "total_tokens": 12}
}
```

The vector above is abbreviated for shape illustration; production length is exactly the selected profile's dimensions. Unit L2 norm tolerance is 1e-5. Batch results preserve order; invalid items reject the entire request before inference. Operational failure during a batch returns an error rather than partial success.

## POST /api/embed

Use the same model/input/input_type/dimensions/expected_profile_id semantics and inference path. Return Ollama-compatible `model`, ordered `embeddings`, `total_duration`, `load_duration`, and `prompt_eval_count`, with additive `profile_id`. Durations are nanoseconds. Since startup preloads the role, per-request load duration is zero while ready. Reject `truncate:true`; overflow is always explicit. `keep_alive` cannot override operator-controlled residency; reject unsupported residency overrides clearly.

## Preparation

Document: tokenize raw text with the pinned reference-equivalent tokenizer settings. Query: tokenize `Instruct: {configured_task}\nQuery:{raw_query}`. No automatic chat template, extra separator space, guessed EOS, or additional Unicode normalization beyond the tokenizer. The pinned tokenizer.json establishes NFC normalization and a TemplateProcessing postprocessor appending `<|endoftext|>` (151643); use that postprocessor rather than appending another token manually. The caller sends raw query text; passing an already formatted string with query role will prefix it again and is a caller error, not a heuristic detection case.

Select last valid token after learned final RMSNorm, slice to profile dimensions, then L2-normalize in float32. Do not run lm_head. Reject zero/nonfinite norms as inference failure.

## Capabilities and readiness

Add worker `GET /v1/embedding-profiles`, forwarded by the gateway, returning format version, profiles, model-role state (`loading`, `ready`, `failed`, `disabled`), sanitized failure reason, and effective limits. GET succeeds for observability even when the role is unready; readiness clients must inspect state and their expected profile. Do not expose filesystem secrets or full raw model errors to clients.

`/v1/models` advertises configured identities and role/readiness metadata consistently. Existing worker `/health` retains its liveness purpose; it is insufficient to assert embedding readiness. Preload is performed at startup when enabled. An operator can verify preload using the profile endpoint and one real nonempty embedding request. No management pull is required.

## Initial limits and scheduling

| Limit | Initial default |
|---|---|
| Request body | 1 MiB |
| Inputs per request | 16 |
| Tokens per input, after preparation | 8192 |
| Total prepared tokens per batch | 16384 |
| Queued HTTP embedding requests | 8, excluding active request |
| Active embedding inference | 1 owner-thread input at a time |

Token, batch, and queue limits are operator-configurable within the admitted memory plan and reported in capabilities; the body has a fixed 1 MiB ceiling. Validate body limits before JSON allocation; validate all prepared token counts before inference. Split queued batches into independently scheduled inputs so interactive query requests can run between indexing inputs. Preserve output ordering. Use bounded fairness so indexing still progresses. No GPU preemption is promised within an input; SC-003 decides whether these defaults are acceptable.

## Errors

OpenAI-style structured envelope: `error.message`, `error.type`, `error.code`, and request ID. Log the detailed backend cause with the same request ID. Preserve status and bounded error body through the gateway.

| HTTP | Code | Condition |
|---|---|---|
| 400 | `invalid_request` | Empty input/batch, unsupported encoding/dimension/role, invalid fields |
| 400 | `context_length_exceeded` | Prepared input/batch token budget exceeded |
| 404 | `model_not_found` | Unknown configured model identity |
| 409 | `embedding_profile_mismatch` | Client assertion does not match served profile |
| 413 | `request_too_large` | Body byte budget exceeded |
| 503 | `model_not_ready` | Loading, failed, disabled, or unavailable admitted memory |
| 503 | `embedding_busy` | Queue full; include Retry-After |
| 500 | `embedding_failed` | Native inference or invalid vector failure |

Client disconnect/deadline cancels queued work and requests bounded cancellation of active work. Do not release memory leases before native completion. Retry only transient readiness/busy/transport failures with bounded backoff; never retry profile or validation errors as if they were overload.
