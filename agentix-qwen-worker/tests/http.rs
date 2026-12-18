use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn fixture(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    Ok(std::env::var_os(name)
        .ok_or_else(|| format!("missing pinned fixture {name}"))?
        .into())
}
fn start(socket: &Path, log: &Path) -> Result<Worker, Box<dyn Error>> {
    Ok(Worker(command(socket, log)?.spawn()?))
}
fn command(socket: &Path, log: &Path) -> Result<Command, Box<dyn Error>> {
    let model = fixture("AGENTIX_QWEN_TEST_MODEL")?;
    let hash = format!("{:x}", Sha256::digest(std::fs::read(&model)?));
    let mut command = Command::new(env!("CARGO_BIN_EXE_agentix-qwen-worker"));
    command
        .env_remove("AGENTIX_QWEN_EMBED_ENABLE")
        .env_remove("AGENTIX_GPU_COORDINATOR")
        .env("AGENTIX_QWEN_COMPUTE", "cpu")
        .env("AGENTIX_QWEN_SOCKET", socket)
        .env("AGENTIX_QWEN_GGUF_SHARDS", model)
        .env("AGENTIX_QWEN_EXPECTED_SHARD_SHA256", hash)
        .env(
            "AGENTIX_QWEN_TOKENIZER",
            fixture("AGENTIX_QWEN_TOKENIZER_PATH")?,
        )
        .env(
            "AGENTIX_QWEN_CHAT_TEMPLATE",
            fixture("AGENTIX_QWEN_TEMPLATE_PATH")?,
        )
        .env("AGENTIX_QWEN_MODEL", "qwen3.8-flash-next")
        .env("AGENTIX_QWEN_CONTEXT", "256")
        .env("AGENTIX_QWEN_PREFILL_CHUNK", "8")
        .env("RAYON_NUM_THREADS", "2")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(log)?);
    Ok(command)
}
fn request(stream: bool, count: usize) -> Value {
    json!({"model":"qwen3.8-flash-next", "messages":[{"role":"user", "content":"Hi"}],
        "max_tokens":count, "temperature":0, "stream":stream})
}

#[tokio::test]
async fn real_library_worker_http_stream_reset_admission_and_disconnect(
) -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let socket = temp.path().join("qwen.sock");
    let log = temp.path().join("worker.log");
    let mut worker = start(&socket, &log)?;
    let client = reqwest::Client::builder()
        .unix_socket(socket.clone())
        .timeout(Duration::from_secs(60))
        .build()?;
    let ready = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(status) = worker.0.try_wait()? {
                return Err(
                    format!("worker exited {status}: {}", std::fs::read_to_string(&log)?).into(),
                );
            }
            if let Ok(response) = client.get("http://localhost/health").send().await {
                if response.status().is_success() {
                    return Ok::<_, Box<dyn Error>>(response.json::<Value>().await?);
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await??;
    assert_eq!(ready["engine"], "rustingstrata");
    let models: Value = client
        .get("http://localhost/v1/models")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(models["data"][0]["id"], "qwen3.8-flash-next");
    let endpoint = "http://localhost/v1/chat/completions";
    let first: Value = client
        .post(endpoint)
        .json(&request(false, 3))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["usage"]["completion_tokens"], 3);
    assert_eq!(first["choices"][0]["finish_reason"], "length");
    let text = first["choices"][0]["message"]["content"]
        .as_str()
        .ok_or("missing content")?;
    assert!(!text.is_empty());
    let stream = client
        .post(endpoint)
        .json(&request(true, 3))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    assert!(stream.ends_with("data: [DONE]\n\n"), "{stream}");
    let mut streamed = String::new();
    for line in stream
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
    {
        if line == "[DONE]" {
            continue;
        }
        let chunk: Value = serde_json::from_str(line)?;
        assert!(chunk.get("error").is_none(), "{chunk}");
        if let Some(delta) = chunk["choices"][0]["delta"]["content"].as_str() {
            streamed.push_str(delta);
        }
    }
    assert_eq!(streamed, text);
    let again: Value = client
        .post(endpoint)
        .json(&request(false, 3))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(again["choices"], first["choices"]);
    let oversized = client
        .post(endpoint)
        .json(&request(false, 256))
        .send()
        .await?;
    assert_eq!(oversized.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        oversized.json::<Value>().await?["error"]["code"],
        "context_length_exceeded"
    );
    let mut unknown = request(false, 1);
    unknown["model"] = json!("missing");
    assert_eq!(
        client.post(endpoint).json(&unknown).send().await?.status(),
        reqwest::StatusCode::NOT_FOUND
    );
    // Stop reading a long SSE response. Backpressure keeps generation active while we probe busy.
    let mut active = client
        .post(endpoint)
        .json(&request(true, 128))
        .send()
        .await?
        .error_for_status()?;
    let _first_chunk = active
        .chunk()
        .await?
        .ok_or("stream ended before first chunk")?;
    let busy = client
        .post(endpoint)
        .json(&request(false, 1))
        .send()
        .await?;
    assert_eq!(busy.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(busy.json::<Value>().await?["error"]["code"], "busy");
    drop(active);
    let after_disconnect = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let response = client
                .post(endpoint)
                .json(&request(false, 1))
                .send()
                .await?;
            if response.status() != reqwest::StatusCode::SERVICE_UNAVAILABLE {
                return response.error_for_status()?.json::<Value>().await;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await??;
    assert_eq!(
        after_disconnect["choices"][0]["message"]["content"],
        &text[..text.len() / 3]
    );
    Ok(())
}

#[tokio::test]
async fn embedding_role_preloads_and_serves_both_adapters_with_profile_guards(
) -> Result<(), Box<dyn Error>> {
    use agentix_api::embeddings::EmbeddingProfile;
    use agentix_qwen::embeddings::{file_sha256, tokenizer_digest};
    let dir = tempfile::tempdir()?;
    let tokenizer = dir.path().join("tokenizer.json");
    let config = dir.path().join("tokenizer_config.json");
    std::fs::write(
        &tokenizer,
        serde_json::to_vec(
            &json!({"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":{"type":"Whitespace"},"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"[UNK]":0,"x":1,"y":2,"z":3},"unk_token":"[UNK]"}}),
        )?,
    )?;
    std::fs::write(&config, b"{}")?;
    let model = fixture("AGENTIX_QWEN_EMBED_TEST_MODEL")?;
    let mut profile =
        EmbeddingProfile::qwen(tokenizer_digest(&[tokenizer.clone(), config.clone()])?, 128);
    profile.dimensions = 64;
    profile.model_sha256 = file_sha256(&model)?;
    let profile_path = dir.path().join("profile.json");
    std::fs::write(&profile_path, serde_json::to_vec(&profile)?)?;
    let socket = dir.path().join("worker.sock");
    let log = dir.path().join("worker.log");
    let mut worker = Worker(
        command(&socket, &log)?
            .env("AGENTIX_QWEN_EMBED_ENABLE", "true")
            .env("AGENTIX_QWEN_EMBED_PROFILE", profile_path)
            .env("AGENTIX_QWEN_EMBED_GGUF", model)
            .env(
                "AGENTIX_QWEN_EMBED_TOKENIZERS",
                std::env::join_paths([tokenizer, config])?,
            )
            .env("AGENTIX_QWEN_EMBED_COMPUTE", "cpu")
            .env("AGENTIX_QWEN_EMBED_CHUNK", "4")
            .spawn()?,
    );
    let client = reqwest::Client::builder()
        .unix_socket(socket)
        .timeout(Duration::from_secs(30))
        .build()?;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(status) = worker.0.try_wait()? {
                return Err(format!("worker {status}: {}", std::fs::read_to_string(&log)?).into());
            }
            if let Ok(response) = client
                .get("http://localhost/v1/embedding-profiles")
                .send()
                .await
            {
                let value: Value = response.json().await?;
                if value["state"] == "failed" {
                    return Err(std::fs::read_to_string(&log)?.into());
                }
                if value["state"] == "ready" {
                    return Ok::<_, Box<dyn Error>>(());
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    let input = json!({"model":profile.model_id,"input":["x y z","y x"],"expected_profile_id":profile.id()});
    let first: Value = client
        .post("http://localhost/api/embed")
        .json(&input)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["profile_id"], profile.id());
    let vectors: Vec<Vec<f32>> = serde_json::from_value(first["embeddings"].clone())?;
    assert_eq!(vectors.len(), 2);
    for vector in &vectors {
        agentix_api::embeddings::validate_vector(vector, 64)?;
    }
    let openai: Value = client
        .post("http://localhost/v1/embeddings")
        .json(&input)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(openai["data"][0]["embedding"], first["embeddings"][0]);
    let mut wrong = input.clone();
    wrong["expected_profile_id"] = json!("incorrect");
    assert_eq!(
        client
            .post("http://localhost/api/embed")
            .json(&wrong)
            .send()
            .await?
            .status(),
        409
    );
    wrong = input.clone();
    wrong["dimensions"] = json!(32);
    assert_eq!(
        client
            .post("http://localhost/api/embed")
            .json(&wrong)
            .send()
            .await?
            .status(),
        400
    );
    wrong = input.clone();
    wrong["input"] = json!("");
    assert_eq!(
        client
            .post("http://localhost/api/embed")
            .json(&wrong)
            .send()
            .await?
            .status(),
        400
    );
    wrong = input.clone();
    wrong["input"] = json!("x ".repeat(129));
    assert_eq!(
        client
            .post("http://localhost/api/embed")
            .json(&wrong)
            .send()
            .await?
            .status(),
        400
    );
    let oversized = "x".repeat(1048577);
    assert_eq!(
        client
            .post("http://localhost/api/embed")
            .body(oversized)
            .send()
            .await?
            .status(),
        413
    );
    let after: Value = client
        .post("http://localhost/api/embed")
        .json(&input)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(after["embeddings"], first["embeddings"]);
    assert!(client
        .post("http://localhost/v1/chat/completions")
        .json(&request(false, 2))
        .send()
        .await?
        .status()
        .is_success());
    Ok(())
}
