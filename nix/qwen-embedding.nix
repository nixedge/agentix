{pkgs}: let
  revision = "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3";
  tokenizer = pkgs.fetchurl {
    name = "qwen3-embedding-tokenizer.json";
    url = "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/resolve/${revision}/tokenizer.json";
    hash = "sha256-3vdvsIaXHHhnuCnCOiYmHjjZ104CE5JTs4rrnfi0tQo=";
  };
  tokenizerConfig = pkgs.fetchurl {
    name = "qwen3-embedding-tokenizer_config.json";
    url = "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/resolve/${revision}/tokenizer_config.json";
    hash = "sha256-JTFT0HOM60xmjS7/lXcU3SvqC1bedyqf3M2Wy/UX5qA=";
  };
  model = pkgs.fetchurl {
    name = "Qwen3-Embedding-0.6B-Q8_0.gguf";
    url = "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/370f27d7550e0def9b39c1f16d3fbaa13aa67728/Qwen3-Embedding-0.6B-Q8_0.gguf?download=true";
    hash = "sha256-BlB8e0JohGnE5ymLCh4W3v8GyvKRzwpbJ4wwgknD5Dk=";
  };
  mkProfile = {
    maxInputTokens ? 8192,
    dimensions ? 1024,
  }:
    pkgs.runCommand "qwen3-embedding-profile.json" {nativeBuildInputs = [pkgs.jq];} ''
      tokenizer_hash=$(sha256sum ${tokenizer} | cut -d ' ' -f 1)
      config_hash=$(sha256sum ${tokenizerConfig} | cut -d ' ' -f 1)
      manifest_hash=$(printf 'agentix.qwen3-tokenizer.v1\0%s%s' "$tokenizer_hash" "$config_hash" | sha256sum | cut -d ' ' -f 1)
      jq -n --arg tokenizer "$manifest_hash" \
        '{version:1,model_id:"Qwen/Qwen3-Embedding-0.6B",checkpoint_revision:"${revision}",model_sha256:"06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439",tokenizer_sha256:$tokenizer,preparation_version:"qwen3_raw_tokenizer_v1",pooling:"last_non_padding_after_final_rmsnorm",dimensions:${toString dimensions},normalization:"prefix_then_l2_float32_v1",query_instruction:"Given a code search query, retrieve relevant code snippets and documentation that answer the query.",max_input_tokens:${toString maxInputTokens},overflow:"reject"}' > "$out"
    '';
in {
  inherit model tokenizer tokenizerConfig mkProfile;
  profile = mkProfile {};
}
