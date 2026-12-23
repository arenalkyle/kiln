#!/usr/bin/env bash
# Sets up self-hosted Linux runners (label kiln-linux) on a dedicated Ubuntu 24.04 machine.
# Run as a normal user with sudo:  setup-linux-runners.sh owner/name REGISTRATION_TOKEN [count]
# The runners run as kiln-ci, an account without sudo, from /srv/kiln-runners.
# Token: gh api -X POST repos/owner/name/actions/runners/registration-token -q .token
set -euo pipefail
repo=${1:?usage: $0 owner/name token [count]}
token=${2:?usage: $0 owner/name token [count]}
count=${3:-3}
ci=kiln-ci
ci_home=/home/$ci
runners=/srv/kiln-runners
gate=/usr/local/lib/kiln/job-gate.sh
as_ci() { sudo -u "$ci" -H "$@"; }

# The same packages as .github/workflows/ci.yml installs on hosted runners, plus git and curl.
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  git curl ca-certificates gh python3 fontconfig fonts-dejavu-core fonts-dejavu-extra \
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

cd /  # kiln-ci cannot read the caller's home
id "$ci" >/dev/null 2>&1 || sudo useradd --create-home --shell /bin/bash "$ci"
sudo chmod 750 "$ci_home"
chmod 700 "$HOME"

as_ci test -x "$ci_home/.cargo/bin/rustup" ||
  curl -fsSL https://sh.rustup.rs | as_ci sh -s -- -y --default-toolchain none
as_ci test -x "$ci_home/.cargo/bin/cargo-nextest" ||
  curl -fsSL https://get.nexte.st/0.9.154/linux | as_ci tar -xzf - -C "$ci_home/.cargo/bin"

# sed reads all of curl's output: a reader that stops early makes curl fail (23).
version=$(curl -fsSL https://api.github.com/repos/actions/runner/releases/latest |
  sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p')
tarball="actions-runner-linux-x64-$version.tar.gz"
[ -f "$HOME/$tarball" ] ||
  curl -fL -o "$HOME/$tarball" "https://github.com/actions/runner/releases/download/v$version/$tarball"

# The screenshot baselines were rendered with DejaVu only.
as_ci mkdir -p "$ci_home/ci-fonts/cache"
as_ci tee "$ci_home/ci-fonts/fonts.conf" >/dev/null <<EOF
<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig><dir>/usr/share/fonts/truetype/dejavu</dir><cachedir>$ci_home/ci-fonts/cache</cachedir></fontconfig>
EOF

# The repo is public. A job runs here only if the owner started it (and started this attempt), and,
# for a pull request, wrote it on a branch of this repo. Failing the hook is not enough: steps with
# `if: always()` and actions' pre-steps would still run. So a refused job's runner process is killed.
sudo install -d -m 755 "${gate%/*}"
sudo tee "$gate" >/dev/null <<'EOF'
#!/bin/bash
/usr/bin/python3 -I - <<'PY' && exit 0
import json, os, sys
OWNER = "__OWNER__"
env = os.environ
event = env.get("GITHUB_EVENT_NAME", "")
ok = env.get("GITHUB_ACTOR") == OWNER and env.get("GITHUB_TRIGGERING_ACTOR") == OWNER
if ok and event in ("pull_request", "pull_request_target"):
    with open(env["GITHUB_EVENT_PATH"], encoding="utf-8") as f:
        pr = json.load(f)["pull_request"]
    head = (pr["head"].get("repo") or {}).get("full_name")
    ok = pr["user"]["login"] == OWNER and head == env.get("GITHUB_REPOSITORY")
elif event not in ("push", "workflow_dispatch", "schedule"):
    ok = False
if ok:
    sys.exit(0)
print(f"::error::this self-hosted runner takes only {OWNER}'s own jobs", flush=True)
sys.exit(1)
PY
kill -9 "$PPID"
exit 1
EOF
sudo sed -i "s/__OWNER__/${repo%/*}/" "$gate"
sudo chmod 755 "$gate"

sudo install -d -m 755 "$runners"
sudo install -d -o "$ci" -g "$ci" -m 750 "$runners/package-target"
for i in $(seq 1 "$count"); do
  name="$(hostname)-$i"
  dir="$runners/actions-runner-$i"
  if sudo test -f "$dir/.runner"; then
    echo "$name is already configured"
    continue
  fi
  sudo install -d -o "$ci" -g "$ci" "$dir"
  as_ci tar -xzf - -C "$dir" <"$HOME/$tarball"
  (
    cd "$dir"
    as_ci ./config.sh --unattended --replace --url "https://github.com/$repo" --token "$token" \
      --name "$name" --labels kiln-linux
    printf '%s\n' LANG=C.UTF-8 RUSTUP_SELF_UPDATE=disable \
      "FONTCONFIG_FILE=$ci_home/ci-fonts/fonts.conf" \
      "ACTIONS_RUNNER_HOOK_JOB_STARTED=$gate" | as_ci tee -a .env >/dev/null
    sudo ./svc.sh install "$ci"
    sudo ./svc.sh start
    # Sticky and root-owned: a job cannot replace .env or .path to drop the gate.
    sudo chown "root:$ci" .
    sudo chmod 1775 .
    sudo chown root:root .env .path
    sudo chmod 644 .env .path
  )
done
