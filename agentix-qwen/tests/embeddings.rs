use agentix_qwen::engine::{Engine, Options};
use rusting_strata::{
    gguf::Gguf,
    model::{Model, State},
};
use std::{error::Error, path::PathBuf};

fn fixture() -> Result<PathBuf, Box<dyn Error>> {
    Ok(std::env::var_os("AGENTIX_QWEN_EMBED_TEST_MODEL")
        .ok_or("missing Nix embedding fixture")?
        .into())
}
fn options(backend: &str, chunk: usize) -> Options {
    Options {
        backend: backend.into(),
        context: 128,
        chunk,
        ..Options::default()
    }
}
fn reference(path: &std::path::Path, tokens: &[u32]) -> Result<Vec<f32>, Box<dyn Error>> {
    let gguf = Gguf::open(path)?;
    let model = Model::load(&gguf)?;
    let mut state = State::new(&model.cfg);
    let mut residual = Vec::new();
    // Existing generative path provides an independent residual checkpoint.
    for &token in tokens {
        residual = model.step_h(&mut state, token).1;
    }
    let weights = model.w.get("output_norm.weight")?.to_f32();
    let rms = (residual.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / residual.len() as f64
        + f64::from(model.cfg.eps))
    .sqrt();
    Ok(residual
        .iter()
        .zip(weights)
        .map(|(&x, w)| (f64::from(x) * f64::from(w) / rms) as f32)
        .collect())
}
fn close(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    let max = actual
        .iter()
        .zip(expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(max < 2e-3, "maximum hidden-state error {max}");
}

#[test]
fn dense_hidden_matches_learned_norm_and_resets_without_logit_shape() -> Result<(), Box<dyn Error>>
{
    let path = fixture()?;
    let expected = reference(&path, &[1, 2, 3, 1, 2])?;
    let engine = Engine::open(path, options("cpu", 2))?;
    assert_eq!(engine.info.hidden_size, 64);
    assert_eq!(engine.info.vocabulary, 256);
    close(&engine.session()?.embed(&[1, 2, 3, 1, 2])?, &expected);
    engine.session()?.embed(&[2, 1])?;
    close(&engine.session()?.embed(&[1, 2, 3, 1, 2])?, &expected);
    {
        let mut session = engine.session()?;
        session.set_cancellation_check(|| true);
        assert!(session.embed(&[1]).is_err());
    }
    close(&engine.session()?.embed(&[1, 2, 3, 1, 2])?, &expected);
    Ok(())
}

#[test]
#[ignore = "explicit local CUDA acceptance"]
fn cuda_dense_hidden_matches_cpu_across_chunks_and_short_inputs() -> Result<(), Box<dyn Error>> {
    let path = fixture()?;
    for chunk in [1, 4, 16] {
        let engine = Engine::open(path.clone(), options("cuda", chunk))?;
        for tokens in [vec![1], vec![2, 1], vec![1, 2, 3, 1, 2, 3, 2, 1, 3]] {
            let actual = engine.session()?.embed(&tokens)?;
            let expected = reference(&path, &tokens)?;
            assert_eq!(actual.len(), expected.len());
            let dot = actual
                .iter()
                .zip(&expected)
                .map(|(&a, &b)| f64::from(a) * f64::from(b))
                .sum::<f64>();
            let magnitude = |v: &[f32]| v.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>().sqrt();
            let cosine = dot / (magnitude(&actual) * magnitude(&expected));
            eprintln!("chunk={chunk}, tokens={}, cosine={cosine}", tokens.len());
            // CUDA prefill quantizes activations; CPU is the scalar unquantized reference.
            assert!(cosine >= 0.999, "CUDA embedding parity: {cosine}");
        }
    }
    Ok(())
}
