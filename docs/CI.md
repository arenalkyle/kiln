# CI

## Where jobs run

| Job | The owner's runs | Anyone else's pull request |
| --- | --- | --- |
| lint, test, package, spike (Windows, Linux) | self-hosted (`kiln-windows`, `kiln-linux`) | GitHub-hosted |
| smoke (Linux) | self-hosted | GitHub-hosted |
| smoke (Windows) | GitHub-hosted: runs the built binaries, compiles nothing | GitHub-hosted |
| everything on macOS | GitHub-hosted | GitHub-hosted |

Windows and Linux CI run on the owner's runners and macOS on GitHub's, with two exceptions on GitHub's: pull requests from other people, and the Windows GUI smoke until the new machine is there.

The `test (windows-latest)` job builds the binaries for Windows smoke after its tests, from the same `target/`. Windows smoke runs even after a failed test.

Windows smoke cannot run on a self-hosted runner: a Windows service has no desktop, so GPUI starts headless and opens no window.

A push or pull request that changes only `docs/`, root `*.md` files or `LICENSE` starts no `ci` run, so the last code commit's run is the one to check.

`ci` and `spike` run on pull requests (drafts too), on pushes to `main` and by hand. A push to a branch without a pull request starts nothing. A pull request run checks the merge with the base, so a conflicting pull request starts no run. Screenshots are the `e2e-<os>` artifacts of the run.

## Keeping other people off the machines

The repository is public, and a pull request can rewrite the workflows, so `runs-on` is only routing. What protects the machines:

1. **GitHub holds fork runs.** Settings, Actions, General: approval is required for all external contributors; only GitHub's actions, `Swatinem/rust-cache` and `taiki-e/install-action` are allowed, pinned to a full commit hash; the workflow token is read-only. Keep it so. A new third-party action has to be added to that list.
2. **A gate on each runner** (`ACTIONS_RUNNER_HOOK_JOB_STARTED`, outside the repository). A job runs only if the owner started it and started this attempt, and, for a pull request, wrote it on a branch of this repository. Approving or re-running someone else's run does not get it through. A refused job's runner process is killed, because a failed hook alone still lets `if: always()` steps run.
3. **A separate Windows account** (`kiln-ci`, not an administrator), denied access to `C:\Development`. It cannot change its gate or runner environment.

On Linux the runners run as `kiln-ci` too, without sudo. The gate and each runner's `.env` belong to root. A job can still alter the runner's own program files, which `kiln-ci` must own for self-updates. Network and SSH hardening of the machine is not part of the setup script.

The gate takes nothing from the workflow: a workflow's `env:` does not reach the hook.

Third-party actions are pinned to commit hashes. To update one, change the hash and the version comment together.

## Setting up or updating runners

The setup scripts are safe to run again: they rewrite the gate and keep configured runners. Run one again after it changes. Do it while no job is running.

Windows, from an elevated PowerShell signed in to `gh`:

```powershell
powershell -ExecutionPolicy Bypass -File .github\scripts\setup-windows-runners.ps1 -Repo arenalkyle/kiln
```

Linux, from any machine signed in to `gh` (`$box` is `user@host` of the runner machine):

```powershell
scp .github\scripts\setup-linux-runners.sh "${box}:"
$token = gh api -X POST repos/arenalkyle/kiln/actions/runners/registration-token -q .token
ssh -t $box "bash setup-linux-runners.sh arenalkyle/kiln $token 5"
```

## Local checks and the settings file

`bash .github/scripts/check.sh` runs on the build machine first and on this machine when its slots are full, or on both when committed changes matter on Windows; uncommitted changes stay here. `--on here` and `--on build` pick one. It holds one slot on a machine while it runs; when all are taken it waits. The slot ends together with the run's cargo processes. Do not use an older cargo wrapper with its own slots: stop setting `KILN_CARGO` to it (`check.sh` unsets a `cargo-slot` one, which would take a second slot inside the first and can deadlock).

Machine settings are in `~/.config/kiln-dev/check.env` (`KILN_CHECK_SETTINGS` names another file). It is optional, sourced by bash, and not part of the repository.

- `KILN_PC_SLOTS`: runs at once on this machine, default 4.
- `KILN_POLL`: seconds between tries while waiting, default 10.
- `KILN_BUILD_HOST`: the Linux build machine, as `ssh` knows it; empty or unset means this machine only. It needs `~/kiln-remote/env.sh` and `~/kiln-remote/incoming/`.
- `KILN_BUILD_SLOTS`: runs at once there, default 4.
- `KILN_BUILD_RUNNERS`, `KILN_PC_RUNNERS`: the CI runners on the build machine and on this machine, names separated by spaces. While one of them runs a job, `check.sh` starts no new build on that machine: it uses the other one, else waits. A build already running finishes and no runner is paused. It asks GitHub through `gh`; with no answer in 15 s the build starts. Empty or unset never waits, for a machine that no longer runs CI.
- `RC`: the Windows resource compiler.
- `RUSTC_WRAPPER` and `SCCACHE_*`: the compile cache.

```bash
export KILN_PC_SLOTS=4
export KILN_BUILD_HOST=
export KILN_BUILD_SLOTS=4
export KILN_BUILD_RUNNERS='kiln-linux-1 kiln-linux-2'
export KILN_PC_RUNNERS='kiln-win-1 kiln-win-2 kiln-win-3'
export RC='C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\rc.exe'
export RUSTC_WRAPPER="$USERPROFILE/tools/sccache-0.23.0/sccache.exe"
export SCCACHE_CACHE_SIZE=30G SCCACHE_BASEDIRS_GIT_ROOT=true SCCACHE_IGNORE_SERVER_IO_ERROR=1
```

## Package builds

`gh workflow run package.yml --ref <branch>`. It runs only by hand and only for the owner, one run at a time (a newer waiting run replaces an older waiting one). The runners of one machine share a release build folder (`package-target`, beside the runner folders). Dependencies stay built there; Kiln's own crates are rebuilt each run. A run with `publish` ticked builds from nothing. Installers are kept as run artifacts for 14 days.

No Docker: it cannot build the macOS or the Windows MSVC installers, the build is already reused outside a container, and giving `kiln-ci` access to Docker would be as good as root.
