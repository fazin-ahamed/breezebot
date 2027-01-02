#!/usr/bin/env bash
# Run once *inside* the existing Instabox Debian VM. No Nest or Slack credentials.
set -euo pipefail
sudo -n apt-get update -qq
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends chromium ffmpeg unzip
id breezy-worker >/dev/null 2>&1 || sudo -n useradd --system --no-create-home --shell /usr/sbin/nologin breezy-worker
sudo -n install -d -m 0755 /opt/breezy-worker
cd /opt/breezy-worker
if [ ! -x venv/bin/python ]; then sudo -n /usr/local/bin/uv venv --python 3.13 venv; fi
sudo -n /usr/local/bin/uv pip install --python venv/bin/python playwright==1.66.1 vosk==0.3.45 piper-tts==1.9.3
if [ ! -f en_US-lessac-medium.onnx ] || [ ! -f en_US-lessac-medium.onnx.json ]; then
  sudo -n venv/bin/python -m piper.download_voices en_US-lessac-medium
fi
if [ ! -d en ]; then
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cd "$work"
  curl -fsSL --max-time 180 https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip -o model.zip
  unzip -q model.zip
  sudo -n mv vosk-model-small-en-us-0.15 /opt/breezy-worker/en
fi
sudo -n -u breezy-worker /opt/breezy-worker/venv/bin/python -I -c 'import vosk, playwright, piper_tts'
