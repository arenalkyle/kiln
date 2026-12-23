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
  git curl ca-certificates \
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

version=$(curl -fsSL https://api.github.com/repos/actions/runner/releases/latest |
  grep -m1 '"tag_name"' | sed -E 's/.*"v([^"]+)".*/\1/')
tarball="actions-runner-linux-x64-$version.tar.gz"
[ -f "$HOME/$tarball" ] ||
  curl -fL -o "$HOME/$tarball" "https://github.com/actions/runner/releases/download/v$version/$tarball"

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
    sudo ./svc.sh install "$USER"
    sudo ./svc.sh start
  )
done
