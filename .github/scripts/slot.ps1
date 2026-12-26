# Windows half of slot.sh: slot.ps1 <count> <command> [<arg>...]; exit 75 when all slots are taken.
$ErrorActionPreference = 'Stop'
# Not $args: `powershell -File` splits an argument such as -x:y in two.
$line = [Environment]::GetCommandLineArgs()
$first = [Array]::IndexOf($line, '-File') + 2
$count = [int]$line[$first]
$command = $line[$first + 1]
$rest = @(for ($i = $first + 2; $i -lt $line.Count; $i++) { $line[$i] })

# The server starts before the job object, so it is not killed with the run.
$wrapper = $env:RUSTC_WRAPPER
if ($wrapper -and [IO.Path]::GetFileNameWithoutExtension($wrapper) -eq 'sccache') {
    # Started apart from this shell, so the server cannot hold the caller's output pipes open. Fails harmlessly if already up.
    try { (Start-Process $wrapper '--start-server' -WindowStyle Hidden -PassThru).WaitForExit(30000) | Out-Null } catch {}
    $ErrorActionPreference = 'Continue'
    $global:LASTEXITCODE = 1
    try { & $wrapper --show-stats *> $null } catch {}
    if ($LASTEXITCODE -ne 0) { Remove-Item Env:RUSTC_WRAPPER }
    $ErrorActionPreference = 'Stop'
}

$held = $null
for ($n = 0; $n -lt $count -and -not $held; $n++) {
    $mutex = New-Object System.Threading.Mutex($false, "Local\$($env:KILN_SLOT_PREFIX)-$n")
    try { if ($mutex.WaitOne(0)) { $held = $mutex } }
    catch [System.Threading.AbandonedMutexException] { $held = $mutex }
}
if (-not $held) { exit 75 }

# Quotes one argument the way the C runtime and MSYS read a command line.
function Quote([string]$arg) {
    '"' + (($arg -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"'
}

try {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class KilnJob
{
    [StructLayout(LayoutKind.Sequential)]
    struct BasicLimits
    {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass, SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct ExtendedLimits
    {
        public BasicLimits Basic;
        public ulong ReadOperations, WriteOperations, OtherOperations, ReadBytes, WriteBytes, OtherBytes;
        public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr CreateJobObject(IntPtr attributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref ExtendedLimits info, int length);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    // The handle is never closed: Windows closes it when this process ends, which kills the job.
    public static void Enter()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        ExtendedLimits limits = new ExtendedLimits();
        limits.Basic.LimitFlags = 0x2000; // kill on job close
        if (job == IntPtr.Zero
            || !SetInformationJobObject(job, 9, ref limits, Marshal.SizeOf(limits))
            || !AssignProcessToJobObject(job, GetCurrentProcess()))
            throw new Win32Exception();
    }
}
'@
    [KilnJob]::Enter()
    [System.Diagnostics.Process]::GetCurrentProcess().PriorityClass = 'BelowNormal'

    # A command that is a script, not an .exe, is run through Git's bash.
    if (-not $command.EndsWith('.exe', 'OrdinalIgnoreCase')) {
        if (Test-Path -LiteralPath "$command.exe") { $command = "$command.exe" }
        else {
            $rest = @($command) + $rest
            $command = $env:KILN_SLOT_BASH
        }
    }
    # Not `& $command @rest`: Windows PowerShell 5.1 damages quotes and drops empty arguments.
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $command
    $start.Arguments = @($rest | ForEach-Object { Quote $_ }) -join ' '
    $start.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::Start($start)
    $process.WaitForExit()
    $code = $process.ExitCode
}
finally { $held.ReleaseMutex() }
exit $code
