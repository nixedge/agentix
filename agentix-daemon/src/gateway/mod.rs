mod anthropic;
mod health;
mod ollama_manage;
mod openai_proxy;
mod proxy;
mod speech_handler;
mod transcription_handler;
mod voices_handler;

use crate::config::Config;
use agentix_router::{RouteTarget, Router as ModelRouter};
use anyhow::Context as _;
use axum::{
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Router,
};
use std::{path::PathBuf, sync::Arc};
use tower_http::trace::TraceLayer;

const EMBEDDING_FALLBACK_HEADER: &str = "x-agentix-embedding-fallback";

#[derive(Clone)]
pub struct AppState {
    pub model_router: Arc<ModelRouter>,
    pub config: Config,
    pub http: reqwest::Client,
    pub llama_socket: PathBuf,
    pub whisper_socket: PathBuf,
    pub piper_bin: PathBuf,
    pub piper_voices_dir: PathBuf,
}

pub fn router(model_router: Arc<ModelRouter>, config: Config) -> anyhow::Result<Router> {
    let http = reqwest::Client::builder()
        .user_agent("agentix-daemon/0.1")
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .context("failed to build HTTP client")?;

    let state = AppState {
        model_router,
        llama_socket: config.llama_socket.clone(),
        whisper_socket: config.whisper_socket.clone(),
        piper_bin: config.piper_bin.clone(),
        piper_voices_dir: config.piper_voices_dir.clone(),
        config,
        http,
    };

    Ok(Router::new()
        .route("/health", get(health::handler))
        .route("/v1/models", get(models_handler))
        .route("/v1/chat/completions", post(chat_completions_handler))
        .route("/v1/responses", post(responses_proxy_handler))
        .route("/v1/embeddings", post(embeddings_handler))
        .route("/v1/embedding-profiles", get(embedding_profiles_handler))
        // Anthropic-native endpoint (for clients using the Anthropic SDK directly)
        .route("/v1/messages", post(messages_handler))
        // Ollama-compatible embedding endpoint (used by ingest/mcp-server)
        .route("/api/embed", post(ollama_embed_handler))
        // Audio transcription (OpenAI-compatible) — proxied to agentix-whisper
        .route(
            "/v1/audio/transcriptions",
            post(transcription_handler::handler),
        )
        // Text-to-speech (OpenAI-compatible) — Piper TTS subprocess
        .route("/v1/audio/speech", post(speech_handler::handler))
        // Piper voice model management
        .route("/v1/audio/voices", get(voices_handler::list_handler))
        .route("/v1/audio/voices", post(voices_handler::pull_handler))
        // Ollama-compatible model management endpoints — proxied to agentix-llama
        .route("/api/pull", post(ollama_manage::pull_handler))
        .route("/api/delete", delete(ollama_manage::delete_handler))
        .route("/api/tags", get(ollama_manage::tags_handler))
        .route("/api/show", post(ollama_manage::show_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state))
}

async fn chat_completions_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let req: agentix_api::ChatCompletionRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("invalid request: {e}")).into_response()
        }
    };

    let target = state
        .model_router
        .route_with_qwen(&req.model, &state.config.qwen_model);
    tracing::debug!(model = %req.model, target = ?target, "routing chat completion");

    match target {
        RouteTarget::Anthropic => anthropic::proxy_chat(&state, headers, body).await,
        RouteTarget::OpenAI => openai_proxy::proxy_chat(&state, headers, body).await,
        RouteTarget::OpenRouter => openai_proxy::proxy_openrouter(&state, headers, body).await,
        RouteTarget::Local | RouteTarget::LocalQwen => {
            if target == RouteTarget::Local && !state.config.llama_enabled {
                return llama_disabled(false);
            }
            let socket = match target {
                RouteTarget::LocalQwen => &state.config.qwen_socket,
                _ => &state.llama_socket,
            };
            proxy::forward(
                socket,
                axum::http::Method::POST,
                "/v1/chat/completions",
                headers,
                Body::from(body),
            )
            .await
        }
    }
}

async fn embeddings_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Some(response) = embedding_route(&state, &headers, &body, "/v1/embeddings").await {
        return response;
    }
    let model = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v["model"].as_str().map(str::to_string))
        .unwrap_or_default();
    tracing::debug!(model = %model, "embeddings request");

    // Try the local llama backend first; fall back to Ollama if unavailable
    let resp = proxy::forward(
        &state.llama_socket,
        axum::http::Method::POST,
        "/v1/embeddings",
        headers.clone(),
        Body::from(body.clone()),
    )
    .await;

    if resp
        .extensions()
        .get::<proxy::BackendUnavailable>()
        .is_some()
    {
        return embedding_fallback(&state, &headers, body, "/v1/embeddings", resp).await;
    }

    resp
}

async fn ollama_embed_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Some(response) = embedding_route(&state, &headers, &body, "/api/embed").await {
        return response;
    }
    let resp = proxy::forward(
        &state.llama_socket,
        axum::http::Method::POST,
        "/api/embed",
        headers.clone(),
        Body::from(body.clone()),
    )
    .await;

    if resp
        .extensions()
        .get::<proxy::BackendUnavailable>()
        .is_some()
    {
        return embedding_fallback(&state, &headers, body, "/api/embed", resp).await;
    }
    resp
}

async fn embedding_fallback(
    state: &AppState,
    headers: &HeaderMap,
    body: axum::body::Bytes,
    path: &str,
    unavailable: Response,
) -> Response {
    // The fallback URL can resolve back to this gateway, including through aliases.
    // Bound the entire fallback chain so a missing backend cannot exhaust sockets.
    if headers.contains_key(EMBEDDING_FALLBACK_HEADER) {
        tracing::warn!(path, "refusing repeated embedding fallback");
        return unavailable;
    }
    let url = format!("{}{path}", state.config.ollama_base_url);
    match state
        .http
        .post(&url)
        .header("content-type", "application/json")
        .header(EMBEDDING_FALLBACK_HEADER, "1")
        .body(body)
        .send()
        .await
    {
        Ok(response) => openai_proxy::relay_response(response).await,
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            format!("embedding fallback to {url} failed: {error:#}"),
        )
            .into_response(),
    }
}

async fn messages_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    anthropic::proxy_messages(&state, headers, body).await
}

fn llama_disabled(capability: bool) -> Response {
    let (status, code) = if capability {
        (
            StatusCode::NOT_IMPLEMENTED,
            "backend_capability_unavailable",
        )
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "backend_unavailable")
    };
    (status, axum::Json(serde_json::json!({"error":{"type":code,"code":code,"message":"The llama backend is disabled for this deployment"}}))).into_response()
}

async fn embedding_route(
    state: &AppState,
    headers: &HeaderMap,
    body: &axum::body::Bytes,
    path: &str,
) -> Option<Response> {
    let value: serde_json::Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => {
            return Some((StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error":{"type":"invalid_request","code":"invalid_request","message":"Invalid embedding JSON"}}))).into_response())
        }
    };
    let Some(model) = value["model"].as_str().filter(|model| !model.is_empty()) else {
        return Some((StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error":{"type":"invalid_request","code":"invalid_request","message":"Embedding model must be a nonempty string"}}))).into_response());
    };
    match agentix_router::route_embedding(model, state.config.qwen_embedding_model.as_deref(), &state.config.llama_models) {
        agentix_router::EmbeddingTarget::Qwen => Some(proxy::forward(&state.config.qwen_socket, axum::http::Method::POST, path, headers.clone(), Body::from(body.clone())).await),
        agentix_router::EmbeddingTarget::Llama if state.config.llama_enabled => None,
        agentix_router::EmbeddingTarget::Llama => Some(llama_disabled(false)),
        agentix_router::EmbeddingTarget::Unknown => Some((StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error":{"type":"model_not_found","code":"model_not_found","message":"Embedding model is not configured"}}))).into_response()),
    }
}

async fn embedding_profiles_handler(State(state): State<AppState>) -> Response {
    if state.config.qwen_embedding_model.is_none() {
        return axum::Json(serde_json::json!({"version":1,"state":"disabled","profiles":[]}))
            .into_response();
    }
    proxy::forward(
        &state.config.qwen_socket,
        axum::http::Method::GET,
        "/v1/embedding-profiles",
        HeaderMap::new(),
        Body::empty(),
    )
    .await
}

async fn responses_proxy_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.llama_enabled {
        return llama_disabled(true);
    }
    proxy::forward(
        &state.llama_socket,
        axum::http::Method::POST,
        "/v1/responses",
        headers,
        Body::from(body),
    )
    .await
}

async fn models_handler(State(state): State<AppState>) -> impl IntoResponse {
    let mut models = vec![];

    let response = proxy::forward(
        &state.config.qwen_socket,
        axum::http::Method::GET,
        "/v1/models",
        HeaderMap::new(),
        Body::empty(),
    )
    .await;
    if response.status().is_success() {
        if let Ok(bytes) = axum::body::to_bytes(response.into_body(), 1 << 20).await {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if let Some(data) = value["data"].as_array() {
                    models.extend_from_slice(data);
                }
            }
        }
    }

    if state.config.llama_enabled {
        // Ask the llama backend for its local models (best-effort)
        let llama_resp = proxy::forward(
            &state.llama_socket,
            axum::http::Method::GET,
            "/v1/models",
            HeaderMap::new(),
            Body::empty(),
        )
        .await;

        if llama_resp.status().is_success() {
            let body_bytes = axum::body::to_bytes(llama_resp.into_body(), 1 << 20).await;
            if let Ok(bytes) = body_bytes {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if let Some(data) = val["data"].as_array() {
                        models.extend_from_slice(data);
                    }
                }
            }
        }
    }
    if state.config.anthropic_api_key.is_some() {
        models.push(
            serde_json::json!({"id":"claude-opus-4-7","object":"model","owned_by":"anthropic"}),
        );
        models.push(
            serde_json::json!({"id":"claude-sonnet-4-6","object":"model","owned_by":"anthropic"}),
        );
        models.push(serde_json::json!({"id":"claude-haiku-4-5-20251001","object":"model","owned_by":"anthropic"}));
    }
    if state.config.openai_api_key.is_some() {
        models.push(serde_json::json!({"id":"gpt-4o","object":"model","owned_by":"openai"}));
    }
    if state.config.openrouter_api_key.is_some() {
        models.push(
            serde_json::json!({"id":"openrouter/*","object":"model","owned_by":"openrouter"}),
        );
    }

    axum::Json(serde_json::json!({ "object": "list", "data": models }))
}

#[cfg(test)]
mod embedding_tests {
    use super::*;
    use anyhow::Result;
    use axum::middleware::{self, Next};
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    use tokio::{
        net::{TcpListener, UnixListener},
        time::timeout,
    };

    fn count_requests(app: Router, calls: Arc<AtomicUsize>) -> Router {
        app.layer(middleware::from_fn(
            move |request: axum::extract::Request, next: Next| {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::Relaxed);
                    next.run(request).await
                }
            },
        ))
    }

    #[tokio::test]
    async fn self_referencing_fallback_is_bounded_for_both_embedding_apis() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let mut config = Config::from_env();
        config.llama_models = vec!["fixture".into()];
        config.llama_socket = temp.path().join("missing.sock");
        config.ollama_base_url = host.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let app = count_requests(router(Arc::new(ModelRouter::new()), config)?, calls.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        for path in ["/api/embed", "/v1/embeddings"] {
            for _ in 0..16 {
                let before = calls.load(Ordering::Relaxed);
                let (status, body) = timeout(Duration::from_secs(1), async {
                    let response = client
                        .post(format!("{host}{path}"))
                        .json(&serde_json::json!({"model":"fixture", "input":["sample"]}))
                        .send()
                        .await?;
                    Ok::<_, anyhow::Error>((response.status(), response.text().await?))
                })
                .await??;
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                assert!(body.contains("backend unavailable"));
                assert_eq!(calls.load(Ordering::Relaxed) - before, 2);
            }
        }
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn backend_capacity_errors_are_relayed_without_fallback() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let socket = temp.path().join("llama.sock");
        let listener = UnixListener::bind(&socket)?;
        let worker = Router::new().fallback(|| async {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                [("retry-after", "3")],
                "GPU capacity: busy",
            )
        });
        let worker_task = tokio::spawn(async move { axum::serve(listener, worker).await });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let mut config = Config::from_env();
        config.llama_models = vec!["fixture".into()];
        config.llama_socket = socket;
        config.ollama_base_url = host.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let app = count_requests(router(Arc::new(ModelRouter::new()), config)?, calls.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        for path in ["/api/embed", "/v1/embeddings"] {
            let before = calls.load(Ordering::Relaxed);
            let response = client
                .post(format!("{host}{path}"))
                .json(&serde_json::json!({"model":"fixture", "input":["sample"]}))
                .send()
                .await?;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "3");
            assert_eq!(response.text().await?, "GPU capacity: busy");
            assert_eq!(calls.load(Ordering::Relaxed) - before, 1);
        }
        task.abort();
        worker_task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn separate_ollama_upstream_still_works() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let upstream = format!("http://{}", listener.local_addr()?);
        let worker =
            Router::new().fallback(|headers: HeaderMap, body: axum::body::Bytes| async move {
                assert_eq!(headers[EMBEDDING_FALLBACK_HEADER], "1");
                ([("content-type", "application/json")], body)
            });
        let worker_task = tokio::spawn(async move { axum::serve(listener, worker).await });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let mut config = Config::from_env();
        config.llama_models = vec!["fixture".into()];
        config.llama_socket = temp.path().join("missing.sock");
        config.ollama_base_url = upstream;
        let app = router(Arc::new(ModelRouter::new()), config)?;
        let task = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        let input = serde_json::json!({"model":"fixture", "input":["sample"]});
        for path in ["/api/embed", "/v1/embeddings"] {
            let response = client
                .post(format!("{host}{path}"))
                .json(&input)
                .send()
                .await?;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.json::<serde_json::Value>().await?, input);
        }
        task.abort();
        worker_task.abort();
        Ok(())
    }
}

#[cfg(test)]
mod qwen_tests {
    use super::*;
    use serde_json::{json, Value};
    use std::error::Error;

    #[tokio::test]
    async fn qwen_routing_lists_worker_and_preserves_busy_errors() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let qwen = temp.path().join("qwen.sock");
        let gateway = temp.path().join("gateway.sock");
        let listener = tokio::net::UnixListener::bind(&qwen)?;
        let worker = Router::new()
            .route(
                "/v1/models",
                get(|| async { axum::Json(json!({"data":[{"id":"qwen-test","object":"model"}]})) }),
            )
            .route(
                "/v1/chat/completions",
                post(|| async {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        axum::Json(json!({"error":{"code":"busy"}})),
                    )
                }),
            );
        let worker_task = tokio::spawn(async move { axum::serve(listener, worker).await });
        let mut config = Config::from_env();
        config.llama_models = vec!["fixture".into()];
        config.qwen_socket = qwen;
        config.qwen_model = "qwen-test".into();
        config.llama_socket = temp.path().join("missing-llama.sock");
        let app = router(Arc::new(ModelRouter::new()), config)?;
        let listener = tokio::net::UnixListener::bind(&gateway)?;
        let gateway_task = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::builder().unix_socket(gateway).build()?;
        let response = client
            .post("http://localhost/v1/chat/completions")
            .json(&json!({"model":"qwen-test","messages":[{"role":"user","content":"Hi"}]}))
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.json::<Value>().await?["error"]["code"], "busy");
        let models: Value = client
            .get("http://localhost/v1/models")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert!(models["data"]
            .as_array()
            .is_some_and(|models| models.iter().any(|model| model["id"] == "qwen-test")));
        worker_task.abort();
        gateway_task.abort();
        Ok(())
    }
}

#[cfg(test)]
mod qwen_embedding_tests {
    use super::*;
    use axum::Json;
    use serde_json::{json, Value};

    #[tokio::test]
    async fn embedding_routes_and_discovery_work_without_llama_or_fallback() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let socket = temp.path().join("qwen.sock");
        let listener = tokio::net::UnixListener::bind(&socket)?;
        let backend = Router::new()
            .route(
                "/api/embed",
                post(|| async { Json(json!({"embeddings":[[1.,0.]],"profile_id":"expected"})) }),
            )
            .route(
                "/v1/embeddings",
                post(|| async {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        [("retry-after", "2")],
                        "embedding queue busy",
                    )
                }),
            )
            .route(
                "/v1/embedding-profiles",
                get(|| async { Json(json!({"version":1,"state":"ready","profiles":[]})) }),
            )
            .route(
                "/v1/models",
                get(|| async { Json(json!({"data":[{"id":"embedding"}]})) }),
            );
        let backend_task = tokio::spawn(async move { axum::serve(listener, backend).await });
        let mut config = Config::from_env();
        config.qwen_socket = socket;
        config.qwen_embedding_model = Some("embedding".into());
        config.llama_enabled = false;
        config.llama_models = vec!["legacy".into()];
        config.llama_socket = temp.path().join("missing.sock");
        config.ollama_base_url = "http://127.0.0.1:1".into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let app = router(Arc::new(ModelRouter::new()), config)?;
        let gateway_task = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .build()?;
        for invalid in ["{", "{}", r#"{"model":3}"#] {
            let response = client
                .post(format!("{host}/api/embed"))
                .body(invalid)
                .send()
                .await?;
            assert_eq!(response.status(), 400);
            assert_eq!(
                response.json::<Value>().await?["error"]["code"],
                "invalid_request"
            );
        }
        let body = json!({"model":"embedding","input":"example"});
        let embedded: Value = client
            .post(format!("{host}/api/embed"))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(embedded["profile_id"], "expected");
        let busy = client
            .post(format!("{host}/v1/embeddings"))
            .json(&body)
            .send()
            .await?;
        assert_eq!(busy.status(), 503);
        assert_eq!(
            busy.headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()),
            Some("2")
        );
        assert_eq!(busy.text().await?, "embedding queue busy");
        for (model, status) in [("unknown/provider", 404), ("legacy", 503)] {
            assert_eq!(
                client
                    .post(format!("{host}/api/embed"))
                    .json(&json!({"model":model,"input":"example"}))
                    .send()
                    .await?
                    .status()
                    .as_u16(),
                status
            );
        }
        assert!(client
            .get(format!("{host}/v1/embedding-profiles"))
            .send()
            .await?
            .status()
            .is_success());
        assert!(client
            .get(format!("{host}/v1/models"))
            .send()
            .await?
            .status()
            .is_success());
        for path in ["/v1/responses", "/api/pull", "/api/show"] {
            assert_eq!(
                client
                    .post(format!("{host}{path}"))
                    .json(&json!({}))
                    .send()
                    .await?
                    .status(),
                501
            );
        }
        assert_eq!(
            client
                .get(format!("{host}/api/tags"))
                .send()
                .await?
                .status(),
            501
        );
        backend_task.abort();
        gateway_task.abort();
        Ok(())
    }
}
