{
  nixosSystem,
  module,
}: let
  evaluated = nixosSystem {
    system = "x86_64-linux";
    modules = [
      module
      ({pkgs, ...}: {
        nixpkgs.config.allowUnfree = true;
        system.stateVersion = "26.11";
        services.agentix = {
          daemon = {
            enable = true;
            package = pkgs.hello;
          };
          qwen = {
            enable = true;
            package = pkgs.hello;
            shards = ["model.gguf"];
            expectedShardSha256 = ["0000000000000000000000000000000000000000000000000000000000000000"];
            embedding.enable = true;
          };
          llama.enable = false;
          whisper.enable = false;
          gpu = {
            enable = true;
            package = pkgs.hello;
            plans."qwen3.8-flash-next" = {
              peakBytes = 1000000000;
              contextTokens = 4096;
              batchTokens = 256;
            };
            plans."Qwen/Qwen3-Embedding-0.6B" = {
              peakBytes = 2000000000;
              contextTokens = 8192;
              batchTokens = 256;
            };
          };
        };
      })
    ];
  };
  c = evaluated.config;
  report = {
    embeddingEnabled = c.systemd.services.agentix-qwen.environment.AGENTIX_QWEN_EMBED_ENABLE;
    expectedRoles = c.systemd.services.agentix-gpu-coordinator.environment.AGENTIX_GPU_WORKERS;
    gatewayLlama = c.systemd.services.agentix-daemon.environment.AGENTIX_LLAMA_ENABLE;
    gatewayEmbedding = c.systemd.services.agentix-daemon.environment.AGENTIX_QWEN_EMBED_MODEL;
    dependencies = c.systemd.services.agentix-daemon.wants;
    coordinatorBefore = c.systemd.services.agentix-gpu-coordinator.before;
  };
in
  assert report.embeddingEnabled == "true";
  assert report.expectedRoles == "qwen,qwen-embedding";
  assert report.gatewayLlama == "false";
  assert report.gatewayEmbedding == "Qwen/Qwen3-Embedding-0.6B";
  assert !(builtins.elem "agentix-llama.service" report.dependencies);
  assert !(builtins.elem "agentix-qwen-embedding.service" report.coordinatorBefore); report
