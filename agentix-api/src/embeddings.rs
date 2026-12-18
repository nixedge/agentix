use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const QWEN_EMBEDDING_MODEL: &str = "Qwen/Qwen3-Embedding-0.6B";
pub const QWEN_EMBEDDING_REVISION: &str = "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3";
pub const QWEN_EMBEDDING_SHA256: &str =
    "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439";
pub const CODE_QUERY_INSTRUCTION: &str = "Given a code search query, retrieve relevant code snippets and documentation that answer the query.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    #[default]
    Document,
    Query,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolePhase {
    Disabled,
    Validating,
    Reserving,
    Loading,
    Ready,
    Draining,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingProfile {
    pub version: u32,
    pub model_id: String,
    pub checkpoint_revision: String,
    pub model_sha256: String,
    pub tokenizer_sha256: String,
    pub preparation_version: String,
    pub pooling: String,
    pub dimensions: usize,
    pub normalization: String,
    pub query_instruction: String,
    pub max_input_tokens: usize,
    pub overflow: String,
}

impl EmbeddingProfile {
    pub fn qwen(tokenizer_sha256: String, max_input_tokens: usize) -> Self {
        Self {
            version: 1,
            model_id: QWEN_EMBEDDING_MODEL.into(),
            checkpoint_revision: QWEN_EMBEDDING_REVISION.into(),
            model_sha256: QWEN_EMBEDDING_SHA256.into(),
            tokenizer_sha256,
            preparation_version: "qwen3_raw_tokenizer_v1".into(),
            pooling: "last_non_padding_after_final_rmsnorm".into(),
            dimensions: 1024,
            normalization: "prefix_then_l2_float32_v1".into(),
            query_instruction: CODE_QUERY_INSTRUCTION.into(),
            max_input_tokens,
            overflow: "reject".into(),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if self.version != 1
            || self.model_id.is_empty()
            || self.checkpoint_revision.is_empty()
            || !digest(&self.model_sha256)
            || !digest(&self.tokenizer_sha256)
            || self.preparation_version != "qwen3_raw_tokenizer_v1"
            || self.pooling != "last_non_padding_after_final_rmsnorm"
            || self.normalization != "prefix_then_l2_float32_v1"
            || self.dimensions == 0
            || self.dimensions > 1024
            || self.max_input_tokens == 0
            || self.max_input_tokens > 32768
            || self.overflow != "reject"
            || self.query_instruction.trim().is_empty()
        {
            return Err("invalid or unsupported embedding profile");
        }
        Ok(())
    }

    pub fn id(&self) -> String {
        // Fixed field order and length prefixes make the encoding independent of JSON map order.
        let mut hash = Sha256::new();
        hash.update(b"agentix.embedding-profile.v1\0");
        for field in [
            self.version.to_string(),
            self.model_id.clone(),
            self.checkpoint_revision.clone(),
            self.model_sha256.clone(),
            self.tokenizer_sha256.clone(),
            self.preparation_version.clone(),
            self.pooling.clone(),
            self.dimensions.to_string(),
            self.normalization.clone(),
            self.query_instruction.clone(),
            self.max_input_tokens.to_string(),
            self.overflow.clone(),
        ] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        format!("sha256:{:x}", hash.finalize())
    }

    pub fn prepare(&self, text: &str, role: InputType) -> String {
        match role {
            InputType::Document => text.to_owned(),
            InputType::Query => format!("Instruct: {}\nQuery:{text}", self.query_instruction),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TextInput {
    Text(String),
    Batch(Vec<String>),
}
impl TextInput {
    pub fn into_texts(self) -> Vec<String> {
        match self {
            Self::Text(text) => vec![text],
            Self::Batch(texts) => texts,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalEmbeddingRequest {
    pub model: String,
    pub input: TextInput,
    #[serde(default)]
    pub input_type: InputType,
    pub dimensions: Option<usize>,
    pub expected_profile_id: Option<String>,
    pub encoding_format: Option<String>,
    pub truncate: Option<bool>,
    pub keep_alive: Option<serde_json::Value>,
}

pub fn normalize_prefix(hidden: &[f32], dimensions: usize) -> Result<Vec<f32>, &'static str> {
    if dimensions == 0 || dimensions > hidden.len() {
        return Err("unsupported embedding dimensions");
    }
    let mut vector = hidden[..dimensions].to_vec();
    let norm = vector.iter().map(|&x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm == 0.0 || !vector.iter().all(|x| x.is_finite()) {
        return Err("zero or nonfinite embedding norm");
    }
    for value in &mut vector {
        *value /= norm;
    }
    Ok(vector)
}

pub fn validate_vector(vector: &[f32], dimensions: usize) -> Result<(), &'static str> {
    if vector.len() != dimensions || vector.iter().any(|x| !x.is_finite()) {
        return Err("embedding dimensions or values invalid");
    }
    let norm = vector.iter().map(|&x| x * x).sum::<f32>().sqrt();
    if (norm - 1.0).abs() > 1e-5 || !norm.is_finite() {
        return Err("embedding is not unit-normalized");
    }
    Ok(())
}

pub fn configured_profile() -> Result<Option<EmbeddingProfile>, String> {
    let Some(path) = std::env::var_os("EMBED_PROFILE") else {
        return Ok(None);
    };
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read EMBED_PROFILE: {e}"))?;
    let profile: EmbeddingProfile =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid EMBED_PROFILE: {e}"))?;
    profile.validate().map_err(str::to_owned)?;
    if std::env::var("EMBED_MODEL")
        .ok()
        .is_some_and(|m| m != profile.model_id)
        || std::env::var("EMBED_DIMENSIONS")
            .ok()
            .is_some_and(|d| d != profile.dimensions.to_string())
    {
        return Err("EMBED_MODEL/EMBED_DIMENSIONS disagree with EMBED_PROFILE".into());
    }
    Ok(Some(profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_profile_id_is_stable() {
        let profile = EmbeddingProfile::qwen(
            "469bfd37511b6081cd7bcf97a91246ef12e417efac5fcfef947c42a64b63aee7".into(),
            8192,
        );
        assert_eq!(
            profile.id(),
            "sha256:a45c4a4bcf1f0fbe5ad74dc2f52b94690bec88babdc96f385789cabe528cf740"
        );
    }

    #[test]
    fn preparation_and_prefix_normalization_are_exact() -> Result<(), &'static str> {
        let profile = EmbeddingProfile::qwen("a".repeat(64), 8192);
        profile.validate()?;
        assert_eq!(profile.prepare(" x\n", InputType::Document), " x\n");
        assert_eq!(
            profile.prepare("where?", InputType::Query),
            format!("Instruct: {CODE_QUERY_INSTRUCTION}\nQuery:where?")
        );
        assert_eq!(normalize_prefix(&[3.0, 4.0, 120.0], 2)?, vec![0.6, 0.8]);
        assert!(normalize_prefix(&[0.0], 1).is_err());
        assert!(normalize_prefix(&[f32::NAN], 1).is_err());
        assert!(validate_vector(&[0.0], 1).is_err());
        Ok(())
    }

    #[test]
    fn identity_roundtrips_and_rejects_equal_dimension_pipeline_changes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let original = EmbeddingProfile::qwen("a".repeat(64), 8192);
        let decoded: EmbeddingProfile = serde_json::from_value(serde_json::to_value(&original)?)?;
        assert_eq!(original.id(), decoded.id());
        for changed in [
            "instruction",
            "tokenizer",
            "weights",
            "preparation",
            "pooling",
        ] {
            let mut other = original.clone();
            match changed {
                "instruction" => other.query_instruction.push(' '),
                "tokenizer" => other.tokenizer_sha256 = "b".repeat(64),
                "weights" => other.model_sha256 = "c".repeat(64),
                "preparation" => other.preparation_version.push('2'),
                _ => other.pooling = "mean".into(),
            }
            assert_ne!(original.id(), other.id(), "{changed}");
        }
        Ok(())
    }
}
