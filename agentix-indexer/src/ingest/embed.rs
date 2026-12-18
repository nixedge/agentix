use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::time::sleep;

static HTTP: OnceLock<Client> = OnceLock::new();

fn client() -> &'static Client {
    HTTP.get_or_init(Client::new)
}

const MAX_RETRIES: u32 = 5;
const INITIAL_BACKOFF: Duration = Duration::from_secs(2);

/// Embed a batch of texts via Ollama /api/embed.
/// Retries up to MAX_RETRIES times with exponential backoff on transient errors.
pub async fn embed_batch(texts: &[&str]) -> Result<Vec<Vec<f32>>> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let profile = agentix_api::embeddings::configured_profile().map_err(anyhow::Error::msg)?;
    let model = profile
        .as_ref()
        .map(|p| p.model_id.clone())
        .unwrap_or_else(|| {
            std::env::var("EMBED_MODEL")
                .unwrap_or_else(|_| "hf.co/jinaai/jina-code-embeddings-1.5b-GGUF:Q8_0".into())
        });
    embed_for_profile(&host, &model, texts, profile.as_ref()).await
}

pub async fn embed_batch_for_store(
    store: &agentix_store::Store,
    texts: &[&str],
) -> Result<Vec<Vec<f32>>> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    embed_for_profile(&host, store.model(), texts, store.embedding_profile()).await
}

async fn embed_for_profile(
    host: &str,
    model: &str,
    texts: &[&str],
    profile: Option<&agentix_api::embeddings::EmbeddingProfile>,
) -> Result<Vec<Vec<f32>>> {
    if profile.is_some() {
        // Tokenization stays server-side; single inputs avoid guessing aggregate
        // token budgets from bytes or retrying validation failures.
        let mut vectors = Vec::with_capacity(texts.len());
        for &text in texts {
            vectors.extend(embed_profile_at(host, model, &[text], INITIAL_BACKOFF, profile).await?);
        }
        return Ok(vectors);
    }

    embed_profile_at(host, model, texts, INITIAL_BACKOFF, profile).await
}

#[cfg(test)]
async fn embed_batch_at(
    host: &str,
    model: &str,
    texts: &[&str],
    initial_backoff: Duration,
) -> Result<Vec<Vec<f32>>> {
    embed_profile_at(host, model, texts, initial_backoff, None).await
}

async fn embed_profile_at(
    host: &str,
    model: &str,
    texts: &[&str],
    initial_backoff: Duration,
    profile: Option<&agentix_api::embeddings::EmbeddingProfile>,
) -> Result<Vec<Vec<f32>>> {
    anyhow::ensure!(
        profile.is_some() || model != agentix_api::embeddings::QWEN_EMBEDDING_MODEL,
        "Qwen indexing requires EMBED_PROFILE"
    );
    if let Some(profile) = &profile {
        anyhow::ensure!(
            profile.model_id == model,
            "embedding model/profile mismatch"
        );
    }
    let body = serde_json::json!({
        "model": model,
        "input": texts,
        "input_type": "document",
        "expected_profile_id": profile.as_ref().map(|p| p.id()),
    });

    let mut last_err = anyhow!("no attempts made");
    let url = format!("{host}/api/embed");

    for attempt in 0..=MAX_RETRIES {
        if attempt > 0 {
            let backoff = initial_backoff * 2u32.pow(attempt - 1);
            tracing::warn!(
                attempt,
                backoff_secs = backoff.as_secs(),
                "Ollama request failed, retrying..."
            );
            sleep(backoff).await;
        }

        let send_result = client()
            .post(&url)
            .json(&body)
            .timeout(Duration::from_secs(1800))
            .send()
            .await;

        let resp = match send_result {
            Ok(r) => r,
            Err(e) if e.is_timeout() || e.is_connect() => {
                last_err = anyhow!(e).context("Ollama request failed (is Ollama running?)");
                continue;
            }
            Err(e) => return Err(anyhow!(e).context("Ollama request failed (is Ollama running?)")),
        };

        let status = resp.status();
        if !status.is_success() {
            let detail = resp.text().await.unwrap_or_default();
            let detail = detail.chars().take(1000).collect::<String>();
            let error = anyhow!("Embedding service returned HTTP {status}: {detail}");
            let retryable = if profile.is_some() {
                matches!(status.as_u16(), 429 | 502 | 503 | 504)
            } else {
                status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            };
            if retryable {
                if attempt < MAX_RETRIES {
                    eprintln!("{error}; retrying ({}/{MAX_RETRIES})", attempt + 1);
                }
                last_err = error;
                continue;
            }
            return Err(error);
        }

        let data: serde_json::Value = resp.json().await?;
        if let Some(profile) = &profile {
            anyhow::ensure!(
                data["profile_id"].as_str() == Some(profile.id().as_str()),
                "embedding response profile mismatch"
            );
        }
        let embeddings: Vec<Vec<f32>> = data["embeddings"]
            .as_array()
            .context("missing 'embeddings' in Ollama response")?
            .iter()
            .map(|e| -> Result<Vec<f32>> {
                e.as_array()
                    .context("invalid embedding vector")?
                    .iter()
                    .map(|x| {
                        x.as_f64()
                            .map(|v| v as f32)
                            .context("invalid embedding value")
                    })
                    .collect()
            })
            .collect::<Result<_>>()?;
        anyhow::ensure!(
            embeddings.len() == texts.len(),
            "embedding batch length mismatch"
        );
        for vector in &embeddings {
            anyhow::ensure!(
                !vector.is_empty() && vector.iter().all(|x| x.is_finite()),
                "invalid embedding values"
            );
            if let Some(profile) = &profile {
                agentix_api::embeddings::validate_vector(vector, profile.dimensions)
                    .map_err(anyhow::Error::msg)?;
            }
        }

        return Ok(embeddings);
    }

    Err(last_err.context(format!("Ollama request failed after {MAX_RETRIES} retries")))
}

pub async fn ensure_embed_model() -> Result<()> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    if let Some(profile) =
        agentix_api::embeddings::configured_profile().map_err(anyhow::Error::msg)?
    {
        let response = client()
            .get(format!("{host}/v1/embedding-profiles"))
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        let status = response.status();
        anyhow::ensure!(
            status.is_success(),
            "Embedding readiness returned HTTP {status}"
        );
        let capabilities: serde_json::Value = response.json().await?;
        anyhow::ensure!(
            capabilities["version"] == 1 && capabilities["state"] == "ready",
            "Embedding role is not ready"
        );
        let expected = profile.id();
        let matched = capabilities["profiles"].as_array().is_some_and(|profiles| {
            profiles.iter().any(|p| {
                p["profile_id"].as_str() == Some(expected.as_str())
                    && p["profile"] == serde_json::json!(profile)
            })
        });
        anyhow::ensure!(matched, "Embedding readiness profile mismatch");
        return Ok(());
    }
    // Legacy services have no profile discovery. A nonempty probe checks the
    // actual route; any failure remains visible instead of initiating a download.
    embed_batch(&["embedding readiness probe"]).await?;
    Ok(())
}

/// Prepare bounded embedding batches before committing any file in the group.
pub async fn embed_records(
    store: &agentix_store::Store,
    mut records: Vec<agentix_store::Record>,
) -> Result<Vec<agentix_store::Record>> {
    let mut jobs = tokio::task::JoinSet::new();
    for offset in (0..records.len()).step_by(16) {
        let texts = records
            .iter()
            .skip(offset)
            .take(16)
            .map(|r| {
                r.row["content"]
                    .as_str()
                    .map(str::to_owned)
                    .context("missing content")
            })
            .collect::<Result<Vec<_>>>()?;
        let store = store.clone();
        jobs.spawn(async move {
            let refs = texts.iter().map(String::as_str).collect::<Vec<_>>();
            let vectors = embed_batch_for_store(&store, &refs).await?;
            anyhow::ensure!(
                vectors.len() == texts.len(),
                "embedding service returned an incorrect batch length"
            );
            Ok::<_, anyhow::Error>((offset, vectors))
        });
        if jobs.len() >= 4 {
            let result = jobs
                .join_next()
                .await
                .context("missing embedding worker")?
                .context("embedding worker failed")??;
            apply_vectors(&mut records, result)?;
        }
    }
    while let Some(result) = jobs.join_next().await {
        apply_vectors(&mut records, result.context("embedding worker failed")??)?;
    }
    Ok(records)
}
fn apply_vectors(
    records: &mut [agentix_store::Record],
    (offset, vectors): (usize, Vec<Vec<f32>>),
) -> Result<()> {
    let target = records
        .get_mut(offset..offset + vectors.len())
        .context("embedding batch offset mismatch")?;
    for (record, vector) in target.iter_mut().zip(vectors) {
        record.embedding = Some(vector);
    }
    Ok(())
}

pub async fn flush_files(
    store: &agentix_store::Store,
    collection: &str,
    repo: &str,
    pending: &mut Vec<(String, Vec<agentix_store::Record>)>,
) -> Result<usize> {
    let mut files = Vec::new();
    let mut records = Vec::new();
    for (file, mut batch) in std::mem::take(pending) {
        files.push((file, batch.len()));
        records.append(&mut batch);
    }
    let records = embed_records(store, records).await.with_context(|| {
        let paths = files
            .iter()
            .map(|(file, _)| file.as_str())
            .collect::<Vec<_>>();
        format!(
            "Embedding {collection} for {repo}, files: {}",
            paths.join(", ")
        )
    })?;
    for record in &records {
        store.validate_record(collection, record)?;
    }
    let count = records.len();
    let mut records = records.into_iter();
    for (file, size) in files {
        store
            .replace_file(
                collection,
                repo,
                &file,
                records.by_ref().take(size).collect(),
            )
            .await?;
    }
    Ok(count)
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use axum::{extract::State, http::StatusCode, routing::post, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[derive(Clone)]
    struct Responses {
        statuses: Arc<Vec<(StatusCode, &'static str)>>,
        calls: Arc<AtomicUsize>,
    }

    async fn exercise(
        statuses: Vec<(StatusCode, &'static str)>,
    ) -> Result<(Result<Vec<Vec<f32>>>, usize)> {
        let calls = Arc::new(AtomicUsize::new(0));
        let state = Responses {
            statuses: Arc::new(statuses),
            calls: calls.clone(),
        };
        let router = Router::new()
            .route(
                "/api/embed",
                post(|State(state): State<Responses>| async move {
                    let attempt = state.calls.fetch_add(1, Ordering::Relaxed);
                    state.statuses[attempt.min(state.statuses.len() - 1)]
                }),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let task = tokio::spawn(async move { axum::serve(listener, router).await });
        let result = embed_batch_at(&host, "fixture", &["sample"], Duration::from_millis(1)).await;
        task.abort();
        Ok((result, calls.load(Ordering::Relaxed)))
    }

    #[tokio::test]
    async fn transient_embedding_statuses_retry_and_recover() -> Result<()> {
        let (result, calls) = exercise(vec![
            (StatusCode::BAD_GATEWAY, "upstream restarted"),
            (StatusCode::TOO_MANY_REQUESTS, "busy"),
            (StatusCode::OK, r#"{"embeddings":[[1.0,0.2,0.3,0.4]]}"#),
        ])
        .await?;
        assert_eq!(result?, vec![vec![1.0, 0.2, 0.3, 0.4]]);
        assert_eq!(calls, 3);
        Ok(())
    }

    #[tokio::test]
    async fn transient_embedding_retries_are_bounded_and_keep_error_detail() -> Result<()> {
        let (result, calls) = exercise(vec![(
            StatusCode::SERVICE_UNAVAILABLE,
            "upstream unavailable",
        )])
        .await?;
        let error = format!("{:#}", result.err().context("expected failure")?);
        assert_eq!(calls, MAX_RETRIES as usize + 1);
        assert!(error.contains("503") && error.contains("upstream unavailable"));
        Ok(())
    }

    #[tokio::test]
    async fn permanent_embedding_errors_are_not_retried() -> Result<()> {
        let (result, calls) = exercise(vec![(StatusCode::BAD_REQUEST, "input too long")]).await?;
        let error = format!("{:#}", result.err().context("expected failure")?);
        assert_eq!(calls, 1);
        assert!(error.contains("400") && error.contains("input too long"));
        Ok(())
    }
}
