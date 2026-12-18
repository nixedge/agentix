use agentix_api::embeddings::{EmbeddingProfile, InputType};
use agentix_qwen::{
    embeddings::{file_sha256, tokenizer_digest, Embedder},
    engine::Options,
};
use serde_json::{json, Value};
use std::{error::Error, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() < 5 {
        return Err(
            "usage: embedding-vectors MODEL TOKENIZER CONFIG CASES BACKEND [REFERENCE_JSONL]"
                .into(),
        );
    }
    let model = PathBuf::from(&args[0]);
    let tokenizers = vec![PathBuf::from(&args[1]), PathBuf::from(&args[2])];
    let mut profile = EmbeddingProfile::qwen(tokenizer_digest(&tokenizers)?, 8192);
    profile.model_sha256 = file_sha256(&model)?;
    let engine = Embedder::open(
        model,
        &tokenizers,
        profile,
        Options {
            backend: args[4].clone(),
            context: 8192,
            chunk: 256,
            ..Options::default()
        },
        None,
    )?;
    let cases: Vec<Value> = serde_json::from_slice(&std::fs::read(&args[3])?)?;
    let references = args
        .get(5)
        .map(|path| -> Result<Vec<Value>, Box<dyn Error>> {
            std::fs::read_to_string(path)?
                .lines()
                .map(|line| Ok(serde_json::from_str(line)?))
                .collect()
        })
        .transpose()?;
    for (index, case) in cases.iter().enumerate() {
        let text = case["text"].as_str().ok_or("case lacks text")?;
        let role: InputType = serde_json::from_value(case["input_type"].clone())?;
        let started = Instant::now();
        let tokens = engine.prepare(text, role)?;
        let vector = engine.embed(&tokens, || false)?;
        let mut output = json!({"index":index,"profile_id":engine.profile.id(),"prepared_text":engine.profile.prepare(text,role),"tokens":tokens,"embedding":vector,"seconds":started.elapsed().as_secs_f64()});
        if let Some(references) = &references {
            let reference = references.get(index).ok_or("reference lacks case")?;
            if reference["tokens"] != output["tokens"] {
                return Err(format!("reference token mismatch at {index}").into());
            }
            let expected = reference["embedding"]
                .as_array()
                .ok_or("reference lacks vector")?
                .iter()
                .map(|x| x.as_f64().ok_or("invalid reference float"))
                .collect::<Result<Vec<_>, _>>()?;
            if vector.len() != expected.len() {
                return Err("dimension mismatch".into());
            }
            let dot = vector
                .iter()
                .zip(&expected)
                .map(|(&x, &y)| f64::from(x) * y)
                .sum::<f64>();
            let norm = (vector.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>()
                * expected.iter().map(|x| x * x).sum::<f64>())
            .sqrt();
            let cosine = dot / norm;
            output["reference_cosine"] = json!(cosine);
            if !cosine.is_finite() || cosine < 0.999 {
                return Err(format!("reference parity failed at {index}: {cosine}").into());
            }
        }
        println!("{output}");
    }
    Ok(())
}
