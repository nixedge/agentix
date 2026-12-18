use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub gateway_host: String,
    pub gateway_port: u16,
    pub ollama_base_url: String,
    pub llama_socket: PathBuf,
    pub qwen_socket: PathBuf,
    pub qwen_model: String,
    pub qwen_embedding_model: Option<String>,
    pub llama_enabled: bool,
    pub llama_models: Vec<String>,
    pub whisper_socket: PathBuf,
    pub piper_bin: PathBuf,
    pub piper_voices_dir: PathBuf,

    #[allow(dead_code)] // reserved for future gateway auth
    pub agentix_api_key: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub openai_api_key: Option<String>,
    pub openrouter_api_key: Option<String>,
    pub anthropic_base_url: Option<String>,
    pub openai_base_url: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            gateway_host: std::env::var("AGENTIX_GATEWAY_HOST").unwrap_or_else(|_| "[::]".into()),
            gateway_port: std::env::var("AGENTIX_GATEWAY_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(11434),
            ollama_base_url: std::env::var("OLLAMA_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:11434".into()),
            llama_socket: std::env::var("AGENTIX_LLAMA_SOCKET")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/run/agentix/llama.sock")),
            qwen_socket: std::env::var("AGENTIX_QWEN_SOCKET")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/run/agentix/qwen.sock")),
            qwen_model: std::env::var("AGENTIX_QWEN_MODEL")
                .unwrap_or_else(|_| "qwen3.8-flash-next".into()),
            qwen_embedding_model: std::env::var("AGENTIX_QWEN_EMBED_MODEL")
                .ok()
                .filter(|s| !s.is_empty()),
            llama_enabled: !matches!(
                std::env::var("AGENTIX_LLAMA_ENABLE").as_deref(),
                Ok("false" | "0")
            ),
            llama_models: std::env::var("AGENTIX_LLAMA_MODELS")
                .unwrap_or_else(|_| "hf.co/jinaai/jina-code-embeddings-1.5b-GGUF:Q8_0".into())
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            whisper_socket: std::env::var("AGENTIX_WHISPER_SOCKET")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/run/agentix/whisper.sock")),
            piper_bin: std::env::var("AGENTIX_PIPER_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("piper")),
            piper_voices_dir: std::env::var("AGENTIX_PIPER_VOICES_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/var/lib/agentix/voices")),
            agentix_api_key: std::env::var("AGENTIX_API_KEY").ok(),
            anthropic_api_key: std::env::var("ANTHROPIC_API_KEY").ok(),
            openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
            openrouter_api_key: std::env::var("OPENROUTER_API_KEY").ok(),
            anthropic_base_url: std::env::var("ANTHROPIC_BASE_URL_UPSTREAM").ok(),
            openai_base_url: std::env::var("OPENAI_BASE_URL_UPSTREAM").ok(),
        }
    }
}
