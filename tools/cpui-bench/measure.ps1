param(
    [Parameter(Mandatory)][string]$Workshop,
    [int]$Gifs = -1,
    [switch]$Auto,
    [int]$Seconds = 15
)
$ErrorActionPreference = 'Stop'
if (-not ('BenchMemory' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class BenchMemory {
    [DllImport("psapi.dll",SetLastError=true)] static extern bool GetProcessMemoryInfo(IntPtr process, [Out] byte[] counters, int length);
    public static long PrivateWorkingSet(IntPtr process) {
        // PROCESS_MEMORY_COUNTERS_EX2 on 64-bit Windows, after PrivateUsage.
        var counters = new byte[96];
        if (IntPtr.Size != 8 || !GetProcessMemoryInfo(process,counters,counters.Length) || BitConverter.ToInt32(counters,0)<88) return 0;
        return BitConverter.ToInt64(counters,80);
    }
}
'@
}
$targetDir = Join-Path $PSScriptRoot 'target'
$label = if ($Gifs -lt 0) { 'library' } else { "gif-$Gifs" }
$log = Join-Path $targetDir "$label.log"
$cmdArgs = @('--workshop', ('"' + $Workshop.TrimEnd('\') + '"'))
if ($Gifs -ge 0) { $cmdArgs += @('--gifs', $Gifs) }
if ($Auto) { $cmdArgs += '--auto'; $Seconds = 36 }
$cmdArgs += @('--seconds', $Seconds)
$process = Start-Process -FilePath (Join-Path $targetDir 'release/cpui-bench.exe') -ArgumentList $cmdArgs -PassThru -WindowStyle Hidden -RedirectStandardOutput $log
$clock = [Diagnostics.Stopwatch]::StartNew()
$last = 0.0
$previous = 0.0
$samples = while (-not $process.HasExited -and $clock.Elapsed.TotalSeconds -lt ($Seconds + 2)) {
    Start-Sleep -Milliseconds 1000
    $process.Refresh()
    if ($process.HasExited) { break }
    $time = $clock.Elapsed.TotalSeconds
    $cpu = $process.TotalProcessorTime.TotalSeconds
    [PSCustomObject]@{
        t = [Math]::Round($time,2)
        cpu = [Math]::Round(($cpu - $previous) * 100 / (($time - $last) * [Environment]::ProcessorCount),3)
        privateMiB = [Math]::Round([BenchMemory]::PrivateWorkingSet($process.Handle)/1MB,2)
        workingMiB = [Math]::Round($process.WorkingSet64/1MB,2)
    }
    $last = $time
    $previous = $cpu
}
$samples | Export-Csv -Path (Join-Path $targetDir "$label.csv")
$samples | Format-Table
Get-Content -LiteralPath $log
