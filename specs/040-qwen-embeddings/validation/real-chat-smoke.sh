#!/usr/bin/env bash
# Run through nix develop .#qwen --command bash, after the soak has stopped.
# Arguments: worker binary, coordinator binary, cached chat shard directory, report directory.
set -euo pipefail
worker=$(realpath "$1")
coordinator=$(realpath "$2")
shards=$(realpath "$3")
mkdir -p "$4"
report=$(realpath "$4")
: "${EMBED_PROFILE:?set the pinned profile path}"
: "${EMBED_GGUF:?set the pinned embedding GGUF path}"
: "${EMBED_TOKENIZERS:?set the ordered tokenizer manifest}"
: "${CHAT_TOKENIZER:?set the pinned chat tokenizer}"
: "${CHAT_TEMPLATE:?set the pinned chat template}"
: "${GPU_SMI:?set the Nix-resolved NVIDIA management binary}"
initial_temp=$("$GPU_SMI" --query-gpu=temperature.gpu --format=csv,noheader,nounits)
((initial_temp < 65)) || { echo 'Wait for GPU temperature below 65 C'; exit 1; }
runtime=$(mktemp -d /tmp/agentix-040-real-chat.XXXXXX)
ln -s "$shards/iq3s-00001.gguf" "$runtime/model-00001-of-00002.gguf"
ln -s "$shards/iq3s-00002.gguf" "$runtime/model-00002-of-00002.gguf"
pids=()
cleanup() {
  trap - EXIT TERM INT
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT
trap 'exit 124' TERM INT
SECONDS=0
owner=$$
printf 'timestamp,temperature_C,utilization_percent,memory_MiB,power_W,mem_available_KiB\n' > "$report/resources.csv"
(
  while kill -0 "$owner" 2>/dev/null; do
    value=$(timeout 3 "$GPU_SMI" --query-gpu=temperature.gpu,utilization.gpu,memory.used,power.draw --format=csv,noheader,nounits) || { kill -TERM "$owner"; exit 1; }
    available=0
    while read -r key amount unit; do
      if [[ "$key" == MemAvailable: ]]; then available=$amount; break; fi
    done < /proc/meminfo
    printf '%s,%s,%s\n' "$(date -u +%FT%TZ)" "$value" "$available" >> "$report/resources.csv"
    temperature=${value%%,*}
    if ((temperature >= 65 || available < 8388608 || SECONDS >= 120)); then
      printf 'Stopped at %ss: %s C, %s KiB available\n' "$SECONDS" "$temperature" "$available" > "$report/cutoff.txt"
      kill -TERM "$owner"
      exit 1
    fi
    sleep 1
  done
) &
pids+=("$!")
export AGENTIX_GPU_COORDINATOR="$runtime/gpu.sock"
export AGENTIX_GPU_WORKERS=qwen,qwen-embedding
export AGENTIX_GPU_METRICS_ADDRESS=127.0.0.1:19141
export AGENTIX_GPU_DEVICE=0 AGENTIX_GPU_SAFETY_BYTES=536870912
export AGENTIX_CPU_THREADS=2 RAYON_NUM_THREADS=2 OMP_NUM_THREADS=2
export AGENTIX_QWEN_GGUF_SHARDS="$runtime/model-00001-of-00002.gguf:$runtime/model-00002-of-00002.gguf"
export AGENTIX_QWEN_EXPECTED_SHARD_SHA256=4c1eb2ceb4915e1192f4f386021897bde56a97f40a0bb78bb86465e0f7d2aca3:316b46f3a2dbd68c900f43136ab9449f9dcc3725dfd8c794847c204bc161e113
export AGENTIX_QWEN_TOKENIZER="$CHAT_TOKENIZER" AGENTIX_QWEN_CHAT_TEMPLATE="$CHAT_TEMPLATE"
export AGENTIX_QWEN_SOCKET="$runtime/qwen.sock" AGENTIX_QWEN_GPU_SOCKET="$runtime/qwen-gpu.sock"
export AGENTIX_QWEN_CONTEXT=128 AGENTIX_QWEN_PREFILL_CHUNK=64 AGENTIX_QWEN_EXPERT_MAX_BYTES=536870912
export AGENTIX_QWEN_COMPUTE=cuda STRATA_FIXED_EXPERTS=1
export AGENTIX_QWEN_EMBED_ENABLE=true AGENTIX_QWEN_EMBED_COMPUTE=cuda
export AGENTIX_QWEN_EMBED_PROFILE="$EMBED_PROFILE" AGENTIX_QWEN_EMBED_GGUF="$EMBED_GGUF"
export AGENTIX_QWEN_EMBED_TOKENIZERS="$EMBED_TOKENIZERS" AGENTIX_QWEN_EMBED_CHUNK=256
export AGENTIX_GPU_PLANS
AGENTIX_GPU_PLANS=$(jq -cn --arg hashes "$AGENTIX_QWEN_EXPECTED_SHARD_SHA256" '{"qwen3.8-flash-next":{peak_bytes:6442450944,resident_floor_bytes:0,model_sha256:($hashes|split(":")),context_tokens:128,batch_tokens:64,priority:50},"Qwen/Qwen3-Embedding-0.6B":{peak_bytes:2147483648,resident_floor_bytes:0,model_sha256:["06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439"],context_tokens:8192,batch_tokens:256,priority:10}}')
printf '%s\n' "$AGENTIX_GPU_PLANS" > "$report/gpu-plans.json"
# The coordinator resolves nvidia-smi through PATH; use only the selected binary.
mkdir "$runtime/bin"
ln -s "$GPU_SMI" "$runtime/bin/nvidia-smi"
export PATH="$runtime/bin:$PATH"
"$coordinator" > "$report/coordinator.log" 2>&1 &
coordinator_pid=$!; pids+=("$coordinator_pid")
for _ in {1..100}; do [[ -S "$AGENTIX_GPU_COORDINATOR" ]] && break; sleep 0.05; done
"$worker" > "$report/worker.log" 2>&1 &
worker_pid=$!; pids+=("$worker_pid")
printf '%s\n' "$worker_pid" > "$report/worker.pid"
while :; do
  kill -0 "$worker_pid"
  if curl --silent --fail --max-time 1 --unix-socket "$AGENTIX_QWEN_SOCKET" http://localhost/v1/embedding-profiles > "$report/profiles.json" && jq -e '.state == "ready"' "$report/profiles.json" > /dev/null; then break; fi
  sleep 0.25
done
request='{"model":"qwen3.8-flash-next","messages":[{"role":"user","content":"Say OK."}],"max_tokens":1,"temperature":0}'
chat() {
  curl --silent --show-error --fail-with-body --max-time 30 --unix-socket "$AGENTIX_QWEN_SOCKET" -H 'Content-Type: application/json' --data-binary "$request" http://localhost/v1/chat/completions > "$1"
  jq -e '.choices | length == 1' "$1" > /dev/null
}
chat "$report/chat-before.json"
chat "$report/chat-concurrent.json" &
chat_pid=$!; pids+=("$chat_pid")
curl --silent --show-error --fail-with-body --max-time 30 --unix-socket "$AGENTIX_QWEN_SOCKET" -H 'Content-Type: application/json' --data-binary '{"model":"Qwen/Qwen3-Embedding-0.6B","input":"Where is model routing implemented?","input_type":"query"}' http://localhost/api/embed > "$report/embedding.json"
jq -e '.embeddings | length == 1 and (.[0] | length == 1024)' "$report/embedding.json" > /dev/null
wait "$chat_pid"
chat "$report/chat-after.json"
kill -0 "$worker_pid"
curl --silent --show-error --fail --max-time 5 http://127.0.0.1:19141/metrics > "$report/metrics-active.txt"
"$GPU_SMI" --query-compute-apps=pid,used_gpu_memory --format=csv,noheader,nounits > "$report/gpu-active.csv"
kill -TERM "$worker_pid"
wait "$worker_pid"
curl --silent --show-error --fail --max-time 5 http://127.0.0.1:19141/metrics > "$report/metrics-released.txt"
for role in qwen qwen-embedding; do
  rg "^agentix_gpu_reserved_bytes\\{worker=\"$role\"\\} 0$" "$report/metrics-released.txt" > /dev/null
done
printf 'PASS: actual chat and embedding models answered concurrently in PID %s; leases released; %ss elapsed.\n' "$worker_pid" "$SECONDS" > "$report/result.txt"
cat "$report/result.txt"
