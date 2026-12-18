use crate::{
    engine::{Engine, Options},
    Error, Result,
};
use agentix_api::embeddings::{normalize_prefix, EmbeddingProfile, InputType};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use tokenizers::Tokenizer;

pub fn file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = [0; 65536];
    loop {
        let count = file.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        hash.update(&bytes[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// The ordered manifest is part of the preparation version, including config that defines special tokens.
pub fn tokenizer_digest(paths: &[PathBuf]) -> Result<String> {
    if paths.len() != 2 {
        return Err(Error::Invalid(
            "tokenizer manifest requires tokenizer.json then tokenizer_config.json",
        ));
    }
    let mut hash = Sha256::new();
    hash.update(b"agentix.qwen3-tokenizer.v1\0");
    for path in paths {
        hash.update(file_sha256(path)?.as_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub struct Embedder {
    engine: Engine,
    tokenizer: Tokenizer,
    pub profile: EmbeddingProfile,
}

impl Embedder {
    pub fn open(
        model: PathBuf,
        tokenizer_files: &[PathBuf],
        profile: EmbeddingProfile,
        options: Options,
        lease: Option<agentix_gpu::Lease>,
    ) -> Result<Self> {
        profile.validate().map_err(Error::Invalid)?;
        if options.backend != "cpu" && options.backend != "cuda" {
            return Err(Error::Invalid("embeddings support cpu and cuda only"));
        }
        if options.context != profile.max_input_tokens {
            return Err(Error::Invalid("embedding context must match profile"));
        }
        if file_sha256(&model)? != profile.model_sha256
            || tokenizer_digest(tokenizer_files)? != profile.tokenizer_sha256
        {
            return Err(Error::Invalid("embedding artifact checksum mismatch"));
        }
        let tokenizer_path = tokenizer_files
            .first()
            .ok_or(Error::Invalid("missing tokenizer artifact"))?;
        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| Error::Backend(format!("embedding tokenizer: {e}")))?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(None)
            .map_err(|e| Error::Backend(e.to_string()))?;
        let engine = Engine::open_with_lease(model, options, lease)?;
        if engine.info.architecture != "qwen3" || profile.dimensions > engine.info.hidden_size {
            return Err(Error::Invalid(
                "GGUF architecture or dimensions do not match embedding profile",
            ));
        }
        if tokenizer
            .get_vocab(true)
            .values()
            .any(|&id| id as usize >= engine.info.vocabulary)
        {
            return Err(Error::Invalid(
                "embedding tokenizer exceeds model vocabulary",
            ));
        }
        Ok(Self {
            engine,
            tokenizer,
            profile,
        })
    }

    pub fn prepare(&self, text: &str, role: InputType) -> Result<Vec<u32>> {
        if text.is_empty() {
            return Err(Error::Invalid("empty embedding input"));
        }
        let encoded = self
            .tokenizer
            .encode(self.profile.prepare(text, role), true)
            .map_err(|e| Error::Backend(format!("embedding tokenization: {e}")))?;
        let tokens = encoded.get_ids();
        if tokens.is_empty() {
            return Err(Error::Invalid("input encodes to no tokens"));
        }
        if tokens.len() > self.profile.max_input_tokens {
            return Err(Error::Capacity("embedding context"));
        }
        Ok(tokens.to_vec())
    }

    pub fn embed(
        &self,
        tokens: &[u32],
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Vec<f32>> {
        let mut session = self.engine.session()?;
        session.set_cancellation_check(cancelled);
        let hidden = session.embed(tokens)?;
        normalize_prefix(&hidden, self.profile.dimensions).map_err(Error::Invalid)
    }

    pub fn is_alive(&self) -> bool {
        self.engine.is_alive()
    }
}
