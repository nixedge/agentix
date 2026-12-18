use agentix_api::embeddings::{validate_vector, EmbeddingProfile};
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    error::Error,
    fs::{File, OpenOptions},
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn process(pid: u32) -> Result<Value> {
    let descriptors = std::fs::read_dir(format!("/proc/{pid}/fd"))?.count();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let rss = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or("missing process RSS")?
        .parse::<u64>()?;
    Ok(json!({"pid":pid,"fds":descriptors,"rss_kib":rss}))
}

async fn embed(
    client: &Client,
    host: &str,
    profile: &EmbeddingProfile,
    query: bool,
    openai: bool,
) -> Result<f64> {
    let text = if query {
        "Where does the gateway route embedding requests?".to_owned()
    } else {
        "pub fn route_embedding(model: &str) -> Backend { select_local_model(model) }\n".repeat(32)
    };
    let input = if query {
        json!(text)
    } else {
        json!([text.clone(), text.clone(), text.clone(), text])
    };
    let path = if openai {
        "/v1/embeddings"
    } else {
        "/api/embed"
    };
    let started = Instant::now();
    let response = client.post(format!("{host}{path}")).json(&json!({"model":profile.model_id,"input":input,"input_type":if query {"query"} else {"document"},"expected_profile_id":profile.id()})).send().await?;
    let status = response.status();
    let body: Value = response.json().await?;
    if status.as_u16() == 503 && body["error"]["code"] == "embedding_busy" {
        return Ok(-1.0);
    }
    if !status.is_success() {
        return Err(format!("embedding HTTP {status}: {body}").into());
    }
    if body["profile_id"].as_str() != Some(profile.id().as_str()) {
        return Err("response profile mismatch".into());
    }
    let vectors = if openai {
        body["data"]
            .as_array()
            .ok_or("missing data")?
            .iter()
            .map(|d| d["embedding"].clone())
            .collect::<Vec<_>>()
    } else {
        body["embeddings"]
            .as_array()
            .ok_or("missing embeddings")?
            .clone()
    };
    if vectors.len() != if query { 1 } else { 4 } {
        return Err("batch count mismatch".into());
    }
    for vector in vectors {
        let vector: Vec<f32> = serde_json::from_value(vector)?;
        validate_vector(&vector, profile.dimensions)?;
    }
    Ok(started.elapsed().as_secs_f64())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 5 {
        return Err(
            "usage: embedding-soak LOOPBACK_HOST PROFILE SECONDS WORKER_PID,GATEWAY_PID REPORT_DIR"
                .into(),
        );
    }
    let host = &args[0];
    let url = reqwest::Url::parse(host)?;
    if url.host_str() != Some("127.0.0.1") {
        return Err(
            "acceptance load is restricted to an explicitly started loopback test deployment"
                .into(),
        );
    }
    let profile: EmbeddingProfile = serde_json::from_slice(&std::fs::read(&args[1])?)?;
    profile.validate()?;
    let duration = Duration::from_secs(args[2].parse()?);
    let pids = args[3]
        .split(',')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if pids.len() < 2 {
        return Err("provide worker and gateway PIDs, optionally the coordinator".into());
    }
    let directory = PathBuf::from(&args[4]);
    std::fs::create_dir_all(&directory)?;
    let mut snapshots = OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("resources.jsonl"))?;
    let client = Client::builder().timeout(Duration::from_secs(30)).build()?;
    let capabilities: Value = client
        .get(format!("{host}/v1/embedding-profiles"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if capabilities["state"] != "ready" {
        return Err("embedding role is not ready".into());
    }
    // Warm the largest request shape and connection pool before taking a retained-resource baseline.
    for _ in 0..16 {
        tokio::try_join!(
            embed(&client, host, &profile, true, false),
            embed(&client, host, &profile, false, true)
        )?;
    }
    let baseline = pids
        .iter()
        .map(|&pid| process(pid))
        .collect::<Result<Vec<_>>>()?;
    let started = Instant::now();
    let mut next_snapshot = Duration::ZERO;
    let mut rounds = 0_u64;
    let mut query_latencies = Vec::new();
    let mut busy = 0_u64;
    while started.elapsed() < duration {
        let (query, bulk) = tokio::try_join!(
            embed(&client, host, &profile, true, rounds.is_multiple_of(2)),
            embed(&client, host, &profile, false, !rounds.is_multiple_of(2))
        )?;
        if query >= 0.0 {
            query_latencies.push(query);
        } else {
            busy += 1;
        }
        if bulk < 0.0 {
            busy += 1;
        }
        if rounds.is_multiple_of(8) {
            let request = client.post(format!("{host}/api/embed")).json(&json!({"model":profile.model_id,"input":"fn cancelled() {}\n".repeat(512),"input_type":"document","expected_profile_id":profile.id()}));
            let _ = tokio::time::timeout(Duration::from_millis(1), request.send()).await;
        }
        if rounds.is_multiple_of(32) {
            // Exercise the configured chat path and streaming disconnect cleanup.
            let response = client.post(format!("{host}/v1/chat/completions")).json(&json!({"model":"qwen3.8-flash-next","messages":[{"role":"user","content":"Hi"}],"max_tokens":2,"temperature":0,"stream":true})).send().await?;
            if !response.status().is_success() {
                return Err(format!("chat HTTP {}", response.status()).into());
            }
            let mut response = response;
            let _ = response.chunk().await?;
        }
        if rounds.is_multiple_of(64) {
            let invalid = client.post(format!("{host}/api/embed")).json(&json!({"model":profile.model_id,"input":"invalid profile","expected_profile_id":"wrong"})).send().await?;
            if invalid.status().as_u16() != 409 {
                return Err("mismatch request was not rejected".into());
            }
        }
        if started.elapsed() >= next_snapshot {
            let resources = pids
                .iter()
                .map(|&pid| process(pid))
                .collect::<Result<Vec<_>>>()?;
            let snapshot = json!({"seconds":started.elapsed().as_secs_f64(),"rounds":rounds,"resources":resources});
            writeln!(snapshots, "{snapshot}")?;
            snapshots.flush()?;
            eprintln!("{snapshot}");
            next_snapshot += Duration::from_secs(60);
        }
        rounds += 1;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let final_resources = pids
        .iter()
        .map(|&pid| process(pid))
        .collect::<Result<Vec<_>>>()?;
    for (before, after) in baseline.iter().zip(&final_resources) {
        let before_fds = before["fds"].as_u64().ok_or("invalid fd baseline")?;
        let after_fds = after["fds"].as_u64().ok_or("invalid fd result")?;
        if after_fds > before_fds + 4 {
            return Err(format!("retained descriptors grew: {before} -> {after}").into());
        }
        let before_rss = before["rss_kib"].as_u64().ok_or("invalid RSS baseline")?;
        let after_rss = after["rss_kib"].as_u64().ok_or("invalid RSS result")?;
        if after_rss > before_rss + 16384 {
            return Err(format!("retained host memory grew: {before} -> {after}").into());
        }
    }
    query_latencies.sort_by(f64::total_cmp);
    let p95 = query_latencies
        .get(query_latencies.len().saturating_sub(1) * 95 / 100)
        .copied()
        .ok_or("no successful query requests")?;
    let report = json!({"profile_id":profile.id(),"seconds":started.elapsed().as_secs_f64(),"rounds":rounds,"busy":busy,"query_p95_seconds":p95,"baseline":baseline,"final":final_resources,"scope":"local gateway + real CUDA embedding worker; chat model selected by the test deployment; inspect launch manifest"});
    serde_json::to_writer_pretty(File::create(directory.join("summary.json"))?, &report)?;
    println!("{report}");
    Ok(())
}
