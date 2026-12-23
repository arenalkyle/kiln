# Sets up self-hosted Windows runners (label kiln-windows) as services under a separate,
# non-admin local account, so CI code cannot read your files and its windows stay off your desktop.
# Run from an elevated PowerShell, signed in to `gh` with admin rights on the repo:
#   powershell -ExecutionPolicy Bypass -File .github\scripts\setup-windows-runners.ps1 -Repo owner/name
# Needs Git for Windows and the Visual Studio C++ Build Tools installed machine-wide.
#Requires -RunAsAdministrator
param(
    [Parameter(Mandatory = $true)][string]$Repo,
    [int]$Count = 3,
    [int]$BuildJobs = 4,
    [string]$Root = 'C:\kiln-ci',
    [string]$User = 'kiln-ci',
    # Folders of yours the account must not touch (folders made at a drive root are writable by any user).
    [string[]]$Deny = @('C:\Development')
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Assert-Exit([string]$What) {
    if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

$git = 'C:\Program Files\Git'
if (-not (Test-Path "$git\bin\bash.exe")) { throw "Git for Windows not found in $git" }

# The account. The password is random, and only the services use it.
$bytes = New-Object byte[] 24
[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
$password = 'Aa1!' + [Convert]::ToBase64String($bytes)
$secure = ConvertTo-SecureString $password -AsPlainText -Force
if (Get-LocalUser -Name $User -ErrorAction SilentlyContinue) {
    Set-LocalUser -Name $User -Password $secure
} else {
    New-LocalUser -Name $User -Password $secure -PasswordNeverExpires -Description 'Kiln CI runners' | Out-Null
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $User   # Users
}

# Only admins and the runner account may touch the runner directory.
New-Item -ItemType Directory -Force $Root | Out-Null
icacls $Root /inheritance:r /grant '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' "${User}:(OI)(CI)M" | Out-Null
Assert-Exit 'icacls'
try { Add-MpPreference -ExclusionPath $Root } catch { Write-Warning "Defender exclusion skipped: $_" }

foreach ($folder in $Deny) {
    if (-not (Test-Path $folder)) { continue }
    icacls $folder /deny "${User}:(OI)(CI)F" | Out-Null
    Assert-Exit "icacls (deny $folder)"
}

# The account reads these files and cannot change them.
function Protect-File([string]$Path) {
    icacls $Path /inheritance:r /grant:r '*S-1-5-32-544:F' '*S-1-5-18:F' "${User}:RX" | Out-Null
    Assert-Exit "icacls ($Path)"
}

# Rust and nextest, separate from yours. CARGO_HOME is shared; each runner gets its own RUSTUP_HOME,
# because toolchain installs at the same moment into one folder break it.
$env:RUSTUP_HOME = "$Root\rustup"
$env:CARGO_HOME = "$Root\cargo"
if (-not (Test-Path "$env:CARGO_HOME\bin\rustup.exe")) {
    Invoke-WebRequest 'https://win.rustup.rs/x86_64' -OutFile "$Root\rustup-init.exe" -UseBasicParsing
    & "$Root\rustup-init.exe" -y --no-modify-path --default-toolchain none
    Assert-Exit 'rustup-init'
}
if (-not (Test-Path "$env:CARGO_HOME\bin\cargo-nextest.exe")) {
    Invoke-WebRequest 'https://get.nexte.st/0.9.154/windows' -OutFile "$Root\nextest.zip" -UseBasicParsing
    Expand-Archive "$Root\nextest.zip" "$env:CARGO_HOME\bin" -Force
}

# The runner itself, checked against the digest GitHub publishes for it.
$release = gh api repos/actions/runner/releases/latest | ConvertFrom-Json
Assert-Exit 'gh api (releases)'
$asset = $release.assets | Where-Object { $_.name -match '^actions-runner-win-x64-[\d.]+\.zip$' }
$zip = "$Root\$($asset.name)"
if (-not (Test-Path $zip)) { Invoke-WebRequest $asset.browser_download_url -OutFile $zip -UseBasicParsing }
if ("sha256:$((Get-FileHash $zip -Algorithm SHA256).Hash)" -ne $asset.digest) { throw "Checksum mismatch: $zip" }

# The repo is public. A job runs here only if the owner started it (and started this attempt), and,
# for a pull request, wrote it on a branch of this repo. Failing the hook is not enough: steps with
# `if: always()` and actions' pre-steps would still run. So a refused job's runner process is killed.
$gate = @'
$ErrorActionPreference = 'Stop'
$owner = '__OWNER__'
try {
    $ok = $env:GITHUB_ACTOR -ceq $owner -and $env:GITHUB_TRIGGERING_ACTOR -ceq $owner
    if ($ok -and $env:GITHUB_EVENT_NAME -in 'pull_request', 'pull_request_target') {
        $pr = (Get-Content -Raw -Encoding UTF8 $env:GITHUB_EVENT_PATH | ConvertFrom-Json).pull_request
        $ok = $pr.user.login -ceq $owner -and $pr.head.repo.full_name -ceq $env:GITHUB_REPOSITORY
    } elseif ($env:GITHUB_EVENT_NAME -notin 'push', 'workflow_dispatch', 'schedule') {
        $ok = $false
    }
    if ($ok) { exit 0 }
} catch {
    Write-Host "job gate failed: $_"
}
Write-Host "::error::this self-hosted runner takes only $owner's own jobs"
try {
    $parent = (Get-CimInstance Win32_Process -Filter "ProcessId=$PID").ParentProcessId
    Stop-Process -Id $parent -Force
} catch {
    Get-Process Runner.Worker -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}
exit 1
'@
[IO.File]::WriteAllText("$Root\job-gate.ps1", $gate.Replace('__OWNER__', $Repo.Split('/')[0]))
Protect-File "$Root\job-gate.ps1"

# Git's bash must come first: System32\bash.exe is WSL.
$path = "$git\bin;$env:CARGO_HOME\bin;" + [Environment]::GetEnvironmentVariable('Path', 'Machine')

foreach ($i in 1..$Count) {
    $name = "kiln-win-$i"
    $dir = "$Root\$name"
    if (Test-Path "$dir\.runner") { Protect-File "$dir\.env"; Write-Host "$name is already configured"; continue }
    Expand-Archive $zip $dir -Force
    $envLines = "PATH=$path", "RUSTUP_HOME=$dir\rustup", "RUSTUP_SELF_UPDATE=disable", "PSExecutionPolicyPreference=RemoteSigned", "CARGO_HOME=$env:CARGO_HOME", "CARGO_BUILD_JOBS=$BuildJobs", "ACTIONS_RUNNER_HOOK_JOB_STARTED=$Root\job-gate.ps1"
    [IO.File]::WriteAllLines("$dir\.env", [string[]]$envLines)
    Protect-File "$dir\.env"
    $token = gh api -X POST "repos/$Repo/actions/runners/registration-token" -q .token
    Assert-Exit 'gh api (registration token)'
    & "$dir\config.cmd" --unattended --replace --url "https://github.com/$Repo" --token $token --name $name `
        --labels kiln-windows --runasservice --windowslogonaccount ".\$User" --windowslogonpassword $password
    Assert-Exit "config.cmd for $name"
}

# A rerun changed the password, so give it to every runner service again.
Get-CimInstance Win32_Service -Filter "Name LIKE 'actions.runner.%'" |
    Where-Object { $_.StartName -like "*$User" } |
    ForEach-Object {
        sc.exe config $_.Name password= $password | Out-Null
        Restart-Service $_.Name
    }

gh api "repos/$Repo/actions/runners" -q '.runners[] | [.name, .status] | @tsv'
