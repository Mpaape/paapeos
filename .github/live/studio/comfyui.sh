#!/usr/bin/env bash
# ComfyUI, built here because it publishes no image, on the processor alone.
# Its only checkpoint is an empty file: enough to be listed, and to fail.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18188
# The commit of the tag v0.49.3.
version=a75193d3fb7218b5bc53d8be6f2542a6cbcc5def
if [ "${LIVE_LATEST:-}" = 1 ]; then version=HEAD; fi

docker build --tag comfyui --build-arg "VERSION=$version" - <<'DOCKERFILE'
FROM python:3.12-slim@sha256:d348349087e79cfc52b4a3eda389c62ff9cee8f71f01cafb9e0f4e3e7eb70c14
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates
RUN pip install --no-cache-dir torch torchvision --index-url https://download.pytorch.org/whl/cpu
ARG VERSION
WORKDIR /comfyui
RUN git init -q . && git fetch -q --depth 1 https://github.com/comfyanonymous/ComfyUI "$VERSION" \
  && git checkout -q FETCH_HEAD && pip install --no-cache-dir -r requirements.txt
RUN touch models/checkpoints/empty.safetensors
CMD ["python", "main.py", "--cpu", "--listen", "0.0.0.0", "--disable-auto-launch", "--offline"]
DOCKERFILE
docker run -d --name comfyui -p 127.0.0.1:18188:8188 comfyui
live_wait "$url/queue" 240

# A job paapeOS did not ask for, as someone else's program leaves it.
job=$(curl --fail-with-body --silent --show-error "$url/prompt" -H 'Content-Type: application/json' --data '{"prompt":{
  "1":{"class_type":"EmptyImage","inputs":{"width":64,"height":64,"batch_size":1,"color":255}},
  "2":{"class_type":"SaveImage","inputs":{"images":["1",0],"filename_prefix":"other"}}}}' | jq -r .prompt_id)
ended() { curl --fail --silent "$url/history/$job" | jq --exit-status --arg job "$job" 'has($job)'; }
live_until 60 "the first job" ended

mkdir -p live-artifacts
curl --fail --silent --show-error "$url/history/$job" > live-artifacts/history.json
curl --fail --silent --show-error "$url/queue" > live-artifacts/queue.json

live_export URL "$url"
live_export OTHER_JOB "$job"
