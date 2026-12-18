use llama_cpp_2::{
    context::params::{LlamaContextParams, LlamaPoolingType},
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{params::LlamaModelParams, AddBos, LlamaModel},
};
use serde_json::{json, Value};
use std::{error::Error, num::NonZeroU32};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: embedding-reference MODEL PREPARED_CASES_JSONL".into());
    }
    let mut backend = LlamaBackend::init()?;
    backend.void_logs();
    let model = LlamaModel::load_from_file(
        &backend,
        &args[0],
        &LlamaModelParams::default().with_n_gpu_layers(0),
    )?;
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(8192))
        .with_n_batch(8192)
        .with_embeddings(true)
        .with_pooling_type(LlamaPoolingType::Last)
        .with_n_threads(8)
        .with_n_threads_batch(8);
    let mut context = model.new_context(&backend, params)?;
    for line in std::fs::read_to_string(&args[1])?.lines() {
        let input: Value = serde_json::from_str(line)?;
        let text = input["prepared_text"]
            .as_str()
            .ok_or("missing prepared_text")?;
        // The pinned HF tokenizer's TemplateProcessing appends exactly one EOS.
        // llama.cpp str_to_token(AddBos::Never) does not apply that postprocessor.
        let tokens = model.str_to_token(&format!("{text}<|endoftext|>"), AddBos::Never)?;
        if tokens.is_empty() || tokens.len() > 8192 {
            return Err("invalid reference input length".into());
        }
        context.clear_kv_cache();
        let mut batch = LlamaBatch::new(tokens.len(), 1);
        for (position, &token) in tokens.iter().enumerate() {
            batch.add(token, position as i32, &[0], position + 1 == tokens.len())?;
        }
        context.decode(&mut batch)?;
        let mut vector = context.embeddings_seq_ith(0)?.to_vec();
        let norm = vector
            .iter()
            .map(|&x| f64::from(x).powi(2))
            .sum::<f64>()
            .sqrt();
        if norm == 0.0 || !norm.is_finite() {
            return Err("invalid reference norm".into());
        }
        for x in &mut vector {
            *x = (f64::from(*x) / norm) as f32;
        }
        let ids = tokens.iter().map(|t| t.0).collect::<Vec<_>>();
        println!(
            "{}",
            json!({"index":input["index"],"tokens":ids,"embedding":vector})
        );
    }
    Ok(())
}
