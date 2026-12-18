use anyhow::{Context, Result};
use reqwest::Client;
use std::sync::OnceLock;
use std::time::Duration;

static HTTP: OnceLock<Client> = OnceLock::new();

fn client() -> &'static Client {
    HTTP.get_or_init(Client::new)
}

/// Timeout for query embedding. Must be shorter than the MCP client's request timeout
/// so we can return a descriptive error rather than a generic -32001 timeout.
/// Overridable via EMBED_TIMEOUT_SECS env var.
fn embed_timeout() -> Duration {
    let secs = std::env::var("EMBED_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20u64);
    Duration::from_secs(secs)
}

pub async fn embed(text: &str) -> Result<Vec<f32>> {
    let profile = agentix_api::embeddings::configured_profile().map_err(anyhow::Error::msg)?;
    let ollama_host =
        std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let embed_model = profile
        .as_ref()
        .map(|p| p.model_id.clone())
        .unwrap_or_else(|| {
            std::env::var("EMBED_MODEL")
                .unwrap_or_else(|_| "hf.co/jinaai/jina-code-embeddings-1.5b-GGUF:Q8_0".into())
        });

    tracing::debug!(model = %embed_model, host = %ollama_host, "Embedding query via Ollama");

    embed_profile_at(
        &ollama_host,
        &embed_model,
        text,
        embed_timeout(),
        profile.as_ref(),
    )
    .await
}

pub async fn embed_for_store(store: &agentix_store::Store, text: &str) -> Result<Vec<f32>> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    embed_profile_at(
        &host,
        store.model(),
        text,
        embed_timeout(),
        store.embedding_profile(),
    )
    .await
}

async fn embed_profile_at(
    ollama_host: &str,
    embed_model: &str,
    text: &str,
    timeout: Duration,
    profile: Option<&agentix_api::embeddings::EmbeddingProfile>,
) -> Result<Vec<f32>> {
    if embed_model == agentix_api::embeddings::QWEN_EMBEDDING_MODEL && profile.is_none() {
        anyhow::bail!("Qwen search requires EMBED_PROFILE");
    }
    if let Some(profile) = &profile {
        anyhow::ensure!(
            profile.model_id == embed_model,
            "embedding model/profile mismatch"
        );
    }
    let url = format!("{ollama_host}/api/embed");
    let response = client()
        .post(&url)
        .json(&serde_json::json!({
            "model": embed_model,
            "input": [text],
            "input_type": "query",
            "expected_profile_id": profile.as_ref().map(|p| p.id()),
        }))
        .timeout(timeout)
        .send()
        .await
        .with_context(|| format!("Embedding request to {url} failed (model: {embed_model})"))?;

    let status = response.status();
    if !status.is_success() {
        let detail = match response.text().await {
            Ok(body) if body.trim().is_empty() => "empty response body".to_owned(),
            Ok(body) => body.chars().take(1000).collect(),
            Err(error) => format!("could not read response body: {error}"),
        };
        anyhow::bail!(
            "Embedding service at {url} returned HTTP {status} (model: {embed_model}): {detail}"
        );
    }

    let resp: serde_json::Value = response.json().await.with_context(|| {
        format!("Failed to parse embed response from {url} (model: {embed_model})")
    })?;

    if let Some(profile) = &profile {
        anyhow::ensure!(
            resp["profile_id"].as_str() == Some(profile.id().as_str()),
            "embedding response profile mismatch"
        );
    }
    let batch = resp["embeddings"]
        .as_array()
        .context("missing embedding batch")?;
    anyhow::ensure!(batch.len() == 1, "embedding batch length mismatch");
    let embeddings: Vec<f32> = batch[0]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("no embeddings in response from {embed_model}"))?
        .iter()
        .map(|v| {
            v.as_f64()
                .map(|v| v as f32)
                .context("invalid embedding value")
        })
        .collect::<Result<_>>()?;
    anyhow::ensure!(
        !embeddings.is_empty() && embeddings.iter().all(|v| v.is_finite()),
        "invalid embedding vector"
    );
    if let Some(profile) = profile {
        agentix_api::embeddings::validate_vector(&embeddings, profile.dimensions)
            .map_err(anyhow::Error::msg)?;
    }

    Ok(embeddings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn exercise(status: &str, body: &str) -> Result<(Result<Vec<f32>>, String)> {
        exercise_profile(status, body, None).await
    }

    async fn exercise_profile(
        status: &str,
        body: &str,
        profile: Option<&agentix_api::embeddings::EmbeddingProfile>,
    ) -> Result<(Result<Vec<f32>>, String)> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let host = format!("http://{}", listener.local_addr()?);
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await?;
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await?);
            }
            // Read the request body before closing the connection.
            let headers = String::from_utf8(request)?;
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .context("missing content-length")?;
            let mut body = vec![0; length];
            socket.read_exact(&mut body).await?;
            socket.write_all(response.as_bytes()).await?;
            Ok::<_, anyhow::Error>(())
        });
        let model = profile.map_or("fixture-model", |p| p.model_id.as_str());
        let result =
            embed_profile_at(&host, model, "sample", Duration::from_secs(2), profile).await;
        server.await??;
        Ok((result, host))
    }

    #[tokio::test]
    async fn http_errors_include_endpoint_status_model_and_server_detail() -> Result<()> {
        let (result, host) = exercise(
            "502 Bad Gateway",
            "backend unavailable: Too many open files",
        )
        .await?;
        let error = result
            .err()
            .context("expected embedding failure")?
            .to_string();
        for expected in [
            &host,
            "/api/embed",
            "502 Bad Gateway",
            "fixture-model",
            "Too many open files",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn empty_error_bodies_keep_the_status() -> Result<()> {
        let (result, _) = exercise("503 Service Unavailable", "").await?;
        let error = result
            .err()
            .context("expected embedding failure")?
            .to_string();
        assert!(error.contains("503") && error.contains("empty response body"));
        Ok(())
    }

    #[tokio::test]
    async fn error_detail_is_bounded_without_splitting_unicode() -> Result<()> {
        let (result, _) = exercise("500 Internal Server Error", &"é".repeat(1200)).await?;
        let error = result
            .err()
            .context("expected embedding failure")?
            .to_string();
        assert_eq!(error.matches('é').count(), 1000);
        Ok(())
    }

    #[tokio::test]
    async fn successful_embedding_is_preserved() -> Result<()> {
        let (result, _) = exercise("200 OK", r#"{"embeddings":[[0.25,0.5]]}"#).await?;
        assert_eq!(result?, vec![0.25, 0.5]);
        Ok(())
    }

    #[tokio::test]
    async fn query_response_requires_exact_batch_and_profile() -> Result<()> {
        let mut profile = agentix_api::embeddings::EmbeddingProfile::qwen("a".repeat(64), 8192);
        profile.dimensions = 2;
        for (id, vectors, valid) in [
            (profile.id(), serde_json::json!([[1., 0.]]), true),
            ("wrong".into(), serde_json::json!([[1., 0.]]), false),
            (profile.id(), serde_json::json!([[1., 1.]]), false),
            (profile.id(), serde_json::json!([[1., 0.], [1., 0.]]), false),
        ] {
            let body = serde_json::json!({"profile_id":id,"embeddings":vectors}).to_string();
            let (result, _) = exercise_profile("200 OK", &body, Some(&profile)).await?;
            assert_eq!(result.is_ok(), valid, "{result:?}");
        }
        Ok(())
    }
}
