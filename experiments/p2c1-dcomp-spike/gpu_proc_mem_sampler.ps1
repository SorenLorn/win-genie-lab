param(
    [Parameter(Mandatory=$true)][int]$TargetPid,
    [Parameter(Mandatory=$true)][string]$OutFile,
    [int]$DurationSec = 60
)
$deadline = (Get-Date).AddSeconds($DurationSec)
while ((Get-Date) -lt $deadline) {
    if (-not (Get-Process -Id $TargetPid -ErrorAction SilentlyContinue)) { break }
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    try {
        $sample = Get-Counter '\GPU Process Memory(*)\Dedicated Usage','\GPU Process Memory(*)\Shared Usage' -MaxSamples 1 -ErrorAction Stop
        foreach ($cs in $sample.CounterSamples) {
            if ($cs.InstanceName -like "pid_${TargetPid}_*") {
                $kind = if ($cs.Path -match 'dedicated') { 'dedicated' } else { 'shared' }
                "$now,$TargetPid,$($cs.InstanceName),$kind,$($cs.CookedValue)" | Add-Content -Path $OutFile -Encoding UTF8
            }
        }
    } catch {
        "$now,$TargetPid,error,counter,$($_.Exception.Message -replace ',',';')" | Add-Content -Path $OutFile -Encoding UTF8
    }
    Start-Sleep -Milliseconds 250
}
