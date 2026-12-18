{inputs, ...}: {
  perSystem = {
    config,
    pkgs,
    inputs',
    ...
  }: let
    toolchain = inputs'.fenix.packages.stable.toolchain;
    qwenFixtures = import ../nix/qwen-fixtures.nix {inherit pkgs toolchain;};
    cudaPackages = pkgs.cudaPackages_12;
    libcublasStatic = pkgs.lib.getOutput "static" cudaPackages.libcublas;
    # nvcc uses system("/bin/sh -c ...") internally, which fails on NixOS (no /bin/sh).
    # This wrapper runs cargo inside a bwrap namespace that provides /bin/sh → bash.
    cargoWrapper = pkgs.writeShellScript "cargo" ''
      exec ${pkgs.bubblewrap}/bin/bwrap \
        --dev-bind / / \
        --tmpfs /bin \
        --symlink ${pkgs.bash}/bin/bash /bin/sh \
        -- ${toolchain}/bin/cargo "$@"
    '';
    # Pinned GGUF fixture for integration tests (all-MiniLM-L6-v2, embedding-only, ~25 MB).
    # sha256 obtained via: nix store prefetch-file --json '<url>'
    fixture-model = pkgs.fetchurl {
      name = "all-MiniLM-L6-v2-Q8_0.gguf";
      url = "https://huggingface.co/second-state/All-MiniLM-L6-v2-Embedding-GGUF/resolve/main/all-MiniLM-L6-v2-Q8_0.gguf";
      sha256 = "sha256-JjIVw8rdbhZ0B0GnYkq0y7bI53doi9UzHs+/VoHC+O0=";
    };
  in {
    # Acceptance environment for dynamically loaded CUDA 13.1/NVRTC consumers.
    # The default CUDA 12 shell remains dedicated to existing llama builds.
    devShells.gpu-validation = pkgs.mkShell {
      AGENTIX_VULKAN_SMOKE_SHADER = config.packages.gpu-vulkan-smoke-shader;
      packages = [toolchain pkgs.vulkan-tools pkgs.cudaPackages_13_1.cuda_nvrtc.lib];
      shellHook = ''
        export LD_LIBRARY_PATH="/run/opengl-driver/lib:${pkgs.vulkan-loader}/lib:${pkgs.cudaPackages_13_1.cuda_nvrtc.lib}/lib:''${LD_LIBRARY_PATH:-}"
      '';
    };

    devShells.workspace-tests = pkgs.mkShell {
      packages = with pkgs; [toolchain bubblewrap pkg-config clang cmake ninja libclang.lib onnxruntime openssl alsa-lib protobuf jq ffmpeg-headless];
      LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
      CMAKE_GENERATOR = "Ninja";
      ORT_DYLIB_PATH = "${pkgs.onnxruntime}/lib/libonnxruntime.so";
      LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [pkgs.openssl pkgs.onnxruntime pkgs.stdenv.cc.cc.lib pkgs.alsa-lib];
      AGENTIX_TEST_MODEL_PATH = fixture-model;
      AGENTIX_QWEN_TOKENIZER_PATH = qwenFixtures.tokenizer;
      AGENTIX_QWEN_TEMPLATE_PATH = qwenFixtures.template;
      AGENTIX_QWEN_TEST_MODEL = qwenFixtures.model;
      AGENTIX_QWEN_EMBED_TEST_MODEL = qwenFixtures.embeddingModel;
    };
    devShells.qwen = pkgs.mkShell {
      packages = [toolchain pkgs.pkg-config pkgs.jq];
      AGENTIX_QWEN_TOKENIZER_PATH = qwenFixtures.tokenizer;
      AGENTIX_QWEN_TEMPLATE_PATH = qwenFixtures.template;
      AGENTIX_QWEN_TEST_MODEL = qwenFixtures.model;
      AGENTIX_QWEN_EMBED_TEST_MODEL = qwenFixtures.embeddingModel;
      LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [pkgs.cudaPackages_12.cuda_nvrtc pkgs.vulkan-loader] + ":/run/opengl-driver/lib";
    };
    devShells.default = pkgs.mkShell {
      AGENTIX_VULKAN_SMOKE_SHADER = config.packages.gpu-vulkan-smoke-shader;
      packages = with pkgs; [
        # Rust toolchain (stable from fenix)
        toolchain
        bubblewrap
        pkg-config
        onnxruntime
        openssl
        # C/C++ toolchain required by llama-cpp-sys-2 (cmake build + bindgen)
        clang
        cmake
        ninja
        libclang.lib
        # ALSA development libs for cpal (agentix-voice, agentix-whisper)
        alsa-lib
        alsa-lib.dev
        protobuf
        ffmpeg-headless
        # Ollama
        ollama
        # Python + uv for ingest and MCP server scripts
        uv
        # Utilities
        jq
        just
        # Formatter
        config.treefmt.build.wrapper
        # Lightweight hybrid BM25+semantic search CLI + MCP server (zero-config)
        inputs'.llm-agents.packages.ck
        # Claude Code usage analytics
        inputs'.llm-agents.packages.ccusage
        config.packages.ax-jail
        # CUDA toolkit for building agentix-daemon with --features cuda
        # cuda_cudart: libcudart_static.a is in the default output
        # libcublas: libcublas_static.a is in a separate 'static' output
        cudaPackages.cudatoolkit
        cudaPackages.cuda_cudart
        cudaPackages.libcublas
        libcublasStatic
      ];

      shellHook = ''
        export AGENTIX_QWEN_TOKENIZER_PATH="${qwenFixtures.tokenizer}"
        export AGENTIX_QWEN_TEMPLATE_PATH="${qwenFixtures.template}"
        export AGENTIX_QWEN_TEST_MODEL="${qwenFixtures.model}"
        export AGENTIX_QWEN_EMBED_TEST_MODEL="${qwenFixtures.embeddingModel}"
        export ORT_DYLIB_PATH="${pkgs.onnxruntime}/lib/libonnxruntime.so"
        export LIBCLANG_PATH="${pkgs.libclang.lib}/lib"
        export CMAKE_GENERATOR="Ninja"
        export CMAKE_MAKE_PROGRAM="${pkgs.ninja}/bin/ninja"
        export LD_LIBRARY_PATH="${pkgs.openssl.out}/lib:${pkgs.onnxruntime}/lib:${pkgs.libclang.lib}/lib:${pkgs.stdenv.cc.cc.lib}/lib:${cudaPackages.cuda_cudart}/lib:${cudaPackages.libcublas}/lib:${pkgs.alsa-lib}/lib:$LD_LIBRARY_PATH"
        export CUDA_HOME="${cudaPackages.cudatoolkit}"
        export CUDA_PATH="${cudaPackages.cudatoolkit}"
        export CMAKE_CUDA_COMPILER="${cudaPackages.cudatoolkit}/bin/nvcc"
        # Static CUDA lib search paths for llama-cpp-sys-2.
        # cublas/cudart have a separate 'static' output in nixpkgs (not in the default 'lib' output).
        # lib/stubs contains libcuda.so — the driver API stub needed at link time.
        export RUSTFLAGS="''${RUSTFLAGS:+$RUSTFLAGS }-L ${cudaPackages.cudatoolkit}/lib -L ${cudaPackages.cudatoolkit}/lib/stubs -L ${cudaPackages.cuda_cudart}/lib -L ${libcublasStatic}/lib"
        # nvcc uses system("/bin/sh -c ...") internally, but NixOS has no /bin/sh.
        # Prepend a cargo wrapper that runs the build inside a bwrap namespace with /bin/sh.
        _CARGO_WRAP_DIR=$(mktemp -d)
        ln -s ${cargoWrapper} "$_CARGO_WRAP_DIR/cargo"
        export PATH="$_CARGO_WRAP_DIR:$PATH"
        # Fixture GGUF for integration tests — pinned FOD derivation, no network needed
        export AGENTIX_TEST_MODEL_PATH="${fixture-model}"
        echo "Agentic RAG Stack"
        echo ""
        echo "Services:"
        echo "  nix run .#dev              # Start Ollama + gateway"
        echo ""
        echo "Indexing:"
        echo "  just index /path/to/repo   # Index a codebase"
        echo ""
        echo "Local search index: AGENTIX_LANCE_PATH (default: XDG data directory)"
        echo ""
        echo "MCP server:"
        echo "  just build                 # Build the Rust binary"
        echo "  just mcp                   # Run the MCP server"
        echo "  nix build .#agentix-mcp-server  # Build with Nix (requires Cargo.lock)"
        echo ""
        echo "Quick search (no services needed):"
        echo "  ck search 'query'              # ad-hoc hybrid search"
        echo "  ck --serve                     # lightweight MCP server"
        echo "  ccusage                        # Claude Code usage stats"
      '';
    };
  };
}
