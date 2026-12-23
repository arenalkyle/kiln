#!/usr/bin/env bash
# Sets up self-hosted Linux runners (label kiln-linux) on a dedicated Ubuntu 24.04 machine.
# Run as a normal user with sudo:  setup-linux-runners.sh owner/name REGISTRATION_TOKEN [count]
# Token: gh api -X POST repos/owner/name/actions/runners/registration-token -q .token
set -euo pipefail
repo=${1:?usage: $0 owner/name token [count]}
token=${2:?usage: $0 owner/name token [count]}
count=${3:-3}

# The same packages as .github/workflows/ci.yml installs on hosted runners, plus git and curl.
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  git curl ca-certificates python3 fontconfig fonts-dejavu-core fonts-dejavu-extra \
  build-essential pkg-config clang cmake \
  libasound2-dev libfontconfig-dev libfreetype-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxcb-randr0-dev \
  libvulkan-dev libssl-dev libzstd-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev \
  xvfb xauth mesa-vulkan-drivers libvulkan1

# The service accounts never sleep, so neither should the machine.
sudo systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target

[ -x "$HOME/.cargo/bin/rustup" ] ||
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain none
[ -x "$HOME/.cargo/bin/cargo-nextest" ] ||
  curl -fsSL https://get.nexte.st/0.9.154/linux | tar -xzf - -C "$HOME/.cargo/bin"

# sed reads all of curl's output: a reader that stops early makes curl fail (23).
version=$(curl -fsSL https://api.github.com/repos/actions/runner/releases/latest |
  sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p')
tarball="actions-runner-linux-x64-$version.tar.gz"
[ -f "$HOME/$tarball" ] ||
  curl -fL -o "$HOME/$tarball" "https://github.com/actions/runner/releases/download/v$version/$tarball"

# The screenshot baselines were rendered with DejaVu only.
mkdir -p "$HOME/ci-fonts/cache"
cat >"$HOME/ci-fonts/fonts.conf" <<EOF
<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig><dir>/usr/share/fonts/truetype/dejavu</dir><cachedir>$HOME/ci-fonts/cache</cachedir></fontconfig>
EOF

# The repo is public: take only pushes, manual and scheduled runs, and the owner's own pull requests.
cat >"$HOME/kiln-job-gate.sh" <<EOF
#!/bin/bash
exec /usr/bin/python3 -I - <<'PY'
import json, os, sys
OWNER = "${repo%/*}"
event = os.environ.get("GITHUB_EVENT_NAME", "")
if event in ("push", "workflow_dispatch", "schedule"):
    sys.exit(0)
if event in ("pull_request", "pull_request_target"):
    with open(os.environ["GITHUB_EVENT_PATH"]) as f:
        pr = json.load(f)["pull_request"]
    head = (pr["head"].get("repo") or {}).get("full_name")
    if pr["user"]["login"] == OWNER and head == os.environ.get("GITHUB_REPOSITORY"):
        sys.exit(0)
print(f"::error::this self-hosted runner refuses {event} jobs not opened by {OWNER}")
sys.exit(1)
PY
EOF
chmod +x "$HOME/kiln-job-gate.sh"

for i in $(seq 1 "$count"); do
  name="$(hostname)-$i"
  dir="$HOME/actions-runner-$i"
  if [ -f "$dir/.runner" ]; then
    echo "$name is already configured"
    continue
  fi
  mkdir -p "$dir"
  tar -xzf "$HOME/$tarball" -C "$dir"
  (
    cd "$dir"
    ./config.sh --unattended --replace --url "https://github.com/$repo" --token "$token" \
      --name "$name" --labels kiln-linux
    printf '%s\n' LANG=C.UTF-8 RUSTUP_SELF_UPDATE=disable \
      "FONTCONFIG_FILE=$HOME/ci-fonts/fonts.conf" \
      "ACTIONS_RUNNER_HOOK_JOB_STARTED=$HOME/kiln-job-gate.sh" >>.env
    sudo ./svc.sh install "$USER"
    sudo ./svc.sh start
  )
done
