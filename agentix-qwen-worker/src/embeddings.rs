use super::{api_error, AppState, CancelOnDrop};
use agentix_api::embeddings::{EmbeddingProfile, InputType, LocalEmbeddingRequest, RolePhase};
use agentix_qwen::{
    embeddings::{tokenizer_digest, Embedder},
    engine::Options,
    Error,
};
use axum::{
    body::Bytes,
    extract::{rejection::BytesRejection, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{
    env,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, RwLock, Semaphore};

pub fn enabled() -> bool {
    matches!(
        env::var("AGENTIX_QWEN_EMBED_ENABLE").as_deref(),
        Ok("true" | "1")
    )
}

#[derive(Clone)]
pub struct Role(Arc<RwLock<RoleState>>);
struct RoleState {
    phase: RolePhase,
    profile: Option<EmbeddingProfile>,
    service: Option<Arc<Service>>,
}
struct Service {
    embedder: Arc<Embedder>,
    admitted: Arc<Semaphore>,
    queries: mpsc::Sender<Job>,
    documents: mpsc::Sender<Job>,
    max_batch: usize,
    max_batch_tokens: usize,
    queue_capacity: usize,
}
impl RoleState {
    fn phase(&self) -> RolePhase {
        if self.service.as_ref().is_some_and(|s| {
            !s.embedder.is_alive() || s.queries.is_closed() || s.documents.is_closed()
        }) {
            RolePhase::Failed
        } else {
            self.phase
        }
    }
}
struct Job {
    tokens: Vec<u32>,
    cancelled: Arc<AtomicBool>,
    _permit: Arc<OwnedSemaphorePermit>,
    reply: oneshot::Sender<agentix_qwen::Result<Vec<f32>>>,
}

fn positive(name: &str, default: usize, maximum: usize) -> Result<usize, String> {
    let value = env::var(name)
        .unwrap_or_else(|_| default.to_string())
        .parse::<usize>()
        .map_err(|_| format!("invalid {name}"))?;
    if value == 0 || value > maximum {
        return Err(format!("{name} outside supported range"));
    }
    Ok(value)
}

impl Role {
    pub fn start(gpu: Option<agentix_gpu::Client>) -> Self {
        let role = Self(Arc::new(RwLock::new(RoleState {
            phase: if enabled() {
                RolePhase::Validating
            } else {
                RolePhase::Disabled
            },
            profile: None,
            service: None,
        })));
        if !enabled() {
            return role;
        }
        let status = role.clone();
        tokio::spawn(async move {
            let progress = status.clone();
            let loaded = tokio::task::spawn_blocking(move || load(gpu, &progress)).await;
            match loaded {
                Ok(Ok((embedder, queue, max_batch, max_batch_tokens))) => {
                    let embedder = Arc::new(embedder);
                    let (queries, query_jobs) = mpsc::channel(queue + 1);
                    let (documents, document_jobs) = mpsc::channel(queue + 1);
                    tokio::spawn(schedule(Arc::clone(&embedder), query_jobs, document_jobs));
                    tracing::info!(profile_id = %embedder.profile.id(), model = %embedder.profile.model_id, "Qwen embedding role ready");
                    *status.0.write().await = RoleState {
                        phase: RolePhase::Ready,
                        profile: Some(embedder.profile.clone()),
                        service: Some(Arc::new(Service {
                            embedder,
                            admitted: Arc::new(Semaphore::new(queue + 1)),
                            queries,
                            documents,
                            max_batch,
                            max_batch_tokens,
                            queue_capacity: queue,
                        })),
                    };
                }
                other => {
                    let reason = match other {
                        Ok(Err(reason)) => reason,
                        Err(reason) => reason.to_string(),
                        _ => "unexpected startup state".into(),
                    };
                    tracing::error!(%reason, "Qwen embedding startup failed");
                    status.0.write().await.phase = RolePhase::Failed;
                }
            }
        });
        role
    }

    pub async fn model(&self) -> Option<Value> {
        let state = self.0.read().await;
        state.profile.as_ref().map(|profile| json!({"id": profile.model_id, "object":"model", "owned_by":"agentix", "role":"embedding", "state":state.phase(), "profile_id":profile.id()}))
    }
}

fn load(
    gpu: Option<agentix_gpu::Client>,
    progress: &Role,
) -> Result<(Embedder, usize, usize, usize), String> {
    let profile_path =
        env::var_os("AGENTIX_QWEN_EMBED_PROFILE").ok_or("missing AGENTIX_QWEN_EMBED_PROFILE")?;
    let profile: EmbeddingProfile =
        serde_json::from_slice(&std::fs::read(profile_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    profile.validate().map_err(str::to_owned)?;
    {
        let mut state = progress.0.blocking_write();
        state.profile = Some(profile.clone());
        state.phase = RolePhase::Reserving;
    }
    let model = PathBuf::from(
        env::var_os("AGENTIX_QWEN_EMBED_GGUF").ok_or("missing AGENTIX_QWEN_EMBED_GGUF")?,
    );
    let tokenizers = env::split_paths(
        &env::var_os("AGENTIX_QWEN_EMBED_TOKENIZERS").ok_or("missing tokenizer manifest")?,
    )
    .collect::<Vec<_>>();
    if tokenizer_digest(&tokenizers).map_err(|e| e.to_string())? != profile.tokenizer_sha256 {
        return Err("tokenizer checksum mismatch".into());
    }
    let options = Options {
        backend: env::var("AGENTIX_QWEN_EMBED_COMPUTE").unwrap_or_else(|_| "cuda".into()),
        device: env::var("AGENTIX_QWEN_CUDA_DEVICE")
            .unwrap_or_else(|_| "0".into())
            .parse()
            .map_err(|_| "invalid device")?,
        context: profile.max_input_tokens,
        chunk: positive("AGENTIX_QWEN_EMBED_CHUNK", 256, 8192)?,
        ..Options::default()
    };
    let lease = if let Some(client) = gpu {
        super::gpu::Managed::validate(
            Some(&client),
            &profile.model_id,
            &profile.model_sha256,
            &options,
        )?;
        Some(
            client
                .reserve_model(&profile.model_id)
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    progress.0.blocking_write().phase = RolePhase::Loading;
    let embedder =
        Embedder::open(model, &tokenizers, profile, options, lease).map_err(|e| e.to_string())?;
    Ok((
        embedder,
        positive("AGENTIX_QWEN_EMBED_QUEUE", 8, 128)?,
        positive("AGENTIX_QWEN_EMBED_BATCH", 16, 128)?,
        positive("AGENTIX_QWEN_EMBED_BATCH_TOKENS", 16384, 1048576)?,
    ))
}

async fn schedule(
    embedder: Arc<Embedder>,
    mut queries: mpsc::Receiver<Job>,
    mut documents: mpsc::Receiver<Job>,
) {
    let mut burst = 0;
    loop {
        let next = if burst >= 4 {
            documents.try_recv().ok()
        } else {
            None
        };
        let job = match next {
            Some(job) => {
                burst = 0;
                job
            }
            None => tokio::select! {
                biased;
                Some(job) = queries.recv() => { burst += 1; job },
                Some(job) = documents.recv() => { burst = 0; job },
                else => break,
            },
        };
        if job.cancelled.load(Ordering::Acquire) || job.reply.is_closed() {
            continue;
        }
        let engine = Arc::clone(&embedder);
        let stopped = tokio::task::spawn_blocking(move || {
            let _permit = job._permit;
            let cancelled = job.cancelled;
            let signal = Arc::clone(&cancelled);
            let result = engine.embed(&job.tokens, move || signal.load(Ordering::Acquire));
            let failed = result.is_err() && !cancelled.load(Ordering::Acquire);
            let _ = job.reply.send(result);
            failed
        })
        .await;
        // A native fault can poison a CUDA context. Close this role's queues
        // instead of advertising readiness and repeating invalid inference.
        if !matches!(stopped, Ok(false)) {
            break;
        }
    }
}

pub async fn profiles(State(state): State<AppState>) -> Json<Value> {
    let state = state.embeddings.0.read().await;
    let limits = state.service.as_ref().map(|s| json!({"body_bytes":1048576,"max_inputs":s.max_batch,"max_batch_tokens":s.max_batch_tokens,"max_input_tokens":s.embedder.profile.max_input_tokens,"queue_requests":s.queue_capacity,"available_request_slots":s.admitted.available_permits(),"active_inputs":1}));
    let profiles = state
        .profile
        .as_ref()
        .map(|p| vec![json!({"profile_id":p.id(),"profile":p,"limits":limits})])
        .unwrap_or_default();
    Json(
        json!({"version":1,"state":state.phase(),"failure_reason":if state.phase() == RolePhase::Failed {Some("embedding role failed; inspect worker logs")} else {None},"profiles":profiles}),
    )
}

pub async fn openai(
    State(state): State<AppState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    handle(state, body, false).await
}
pub async fn ollama(
    State(state): State<AppState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    handle(state, body, true).await
}

async fn handle(state: AppState, body: Result<Bytes, BytesRejection>, ollama: bool) -> Response {
    let started = Instant::now();
    let body = match body {
        Ok(body) => body,
        Err(_) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "Request exceeds body limit",
            )
        }
    };
    let request: LocalEmbeddingRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid embedding request",
            )
        }
    };
    let service = match state.embeddings.0.read().await.service.clone() {
        Some(s) if s.embedder.is_alive() => s,
        _ => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "model_not_ready",
                "Embedding role is not ready",
            )
        }
    };
    if request.model != service.embedder.profile.model_id {
        return api_error(
            StatusCode::NOT_FOUND,
            "model_not_found",
            "Embedding model is not configured",
        );
    }
    if request
        .dimensions
        .is_some_and(|d| d != service.embedder.profile.dimensions)
        || request
            .encoding_format
            .as_deref()
            .is_some_and(|s| s != "float")
        || request.truncate == Some(true)
        || request.keep_alive.is_some()
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Unsupported dimensions, encoding, truncation or residency override",
        );
    }
    let profile_id = service.embedder.profile.id();
    if request
        .expected_profile_id
        .as_ref()
        .is_some_and(|id| *id != profile_id)
    {
        return api_error(
            StatusCode::CONFLICT,
            "embedding_profile_mismatch",
            "Expected profile does not match loaded model",
        );
    }
    let texts = request.input.into_texts();
    if texts.is_empty() || texts.len() > service.max_batch || texts.iter().any(String::is_empty) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Empty input or unsupported batch size",
        );
    }
    let permit = match service.admitted.clone().try_acquire_owned() {
        Ok(p) => Arc::new(p),
        Err(_) => {
            let mut response = api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "embedding_busy",
                "Embedding queue is full",
            );
            response
                .headers_mut()
                .insert("retry-after", axum::http::HeaderValue::from_static("1"));
            return response;
        }
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel_on_disconnect = CancelOnDrop(cancelled.clone());
    let role = request.input_type;
    let engine = Arc::clone(&service.embedder);
    let preparing_permit = Arc::clone(&permit);
    let max_tokens = service.max_batch_tokens;
    let prepared = tokio::task::spawn_blocking(move || -> agentix_qwen::Result<_> {
        let _permit = preparing_permit;
        let mut batch = Vec::with_capacity(texts.len());
        let mut total = 0;
        for text in texts {
            let tokens = engine.prepare(&text, role)?;
            total += tokens.len();
            if total > max_tokens {
                return Err(Error::Capacity("batch tokens"));
            }
            batch.push(tokens);
        }
        Ok((batch, total))
    })
    .await;
    let (batch, total) = match prepared {
        Ok(Ok(prepared)) => prepared,
        Ok(Err(Error::Capacity(_))) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "context_length_exceeded",
                "Prepared token budget exceeded",
            )
        }
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Could not prepare embedding inputs",
            )
        }
    };
    let mut vectors = Vec::with_capacity(batch.len());
    for tokens in batch {
        let (reply, result) = oneshot::channel();
        let job = Job {
            tokens,
            cancelled: cancelled.clone(),
            _permit: permit.clone(),
            reply,
        };
        let sender = if role == InputType::Query {
            &service.queries
        } else {
            &service.documents
        };
        if sender.send(job).await.is_err() {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "model_not_ready",
                "Embedding scheduler stopped",
            );
        }
        match result.await {
            Ok(Ok(vector)) => vectors.push(vector),
            reason => {
                let request_id = uuid::Uuid::new_v4().to_string();
                tracing::error!(%request_id, ?reason,"embedding inference failed");
                let response = super::api_error_with_id(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "embedding_failed",
                    "Embedding inference failed; inspect worker logs using X-Request-Id",
                    &request_id,
                );
                return response;
            }
        }
    }
    if ollama {
        Json(json!({"model":request.model,"embeddings":vectors,"profile_id":profile_id,"total_duration":started.elapsed().as_nanos().min(u64::MAX as u128) as u64,"load_duration":0,"prompt_eval_count":total})).into_response()
    } else {
        let data = vectors
            .into_iter()
            .enumerate()
            .map(|(index, vector)| json!({"object":"embedding","index":index,"embedding":vector}))
            .collect::<Vec<_>>();
        Json(json!({"object":"list","model":request.model,"profile_id":profile_id,"data":data,"usage":{"prompt_tokens":total,"total_tokens":total}})).into_response()
    }
}
