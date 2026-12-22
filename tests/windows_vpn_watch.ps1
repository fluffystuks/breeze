# Windows PowerShell 5.1. No elevation, profile access or changes to VPN settings.
param([ValidateRange(1,60)][int]$Minutes = 10)
$ErrorActionPreference = 'Stop'
$curl = (Get-Command curl.exe -CommandType Application | Select-Object -First 1).Source
$log = Join-Path $env:TEMP ("vpn-watch-{0}.csv" -f (Get-Date -Format yyyyMMdd-HHmmss))
'time,probe,exit,http,dns_s,tcp_s,tls_s,first_s,total_s,core' | Set-Content $log -Encoding ASCII
Write-Host "Log: $log"
Write-Host 'Only slow requests, errors and core changes are shown. Ctrl+C to stop.'
$targets = @{
    api = 'http://127.0.0.1:9090/version'
    ru = 'https://ya.ru/'
    global204 = 'https://www.gstatic.com/generate_204'
    telegram = 'https://telegram.org/'
}
$jobs = @()
try {
    foreach ($key in $targets.Keys) {
        $jobs += Start-Job -ArgumentList $curl,$key,$targets[$key],$Minutes -ScriptBlock {
            param($exe,$label,$url,$duration)
            $until = (Get-Date).AddMinutes($duration)
            $fmt = '%{http_code},%{time_namelookup},%{time_connect},%{time_appconnect},%{time_starttransfer},%{time_total}'
            $previous = ''
            while ((Get-Date) -lt $until) {
                $start = Get-Date
                $core = ''
                if ($label -eq 'api') {
                    $core = (@(Get-Process -Name mihomo,meowz -ErrorAction SilentlyContinue |
                        ForEach-Object { "$($_.ProcessName)-$($_.Id)" }) -join '+')
                    if (!$core) { $core = 'none' }
                }
                # Any HTTP reply (including 401 from the controller) proves reachability.
                $data = & $exe -q -4 --noproxy '*' -s -I -m 4 -o NUL -w $fmt $url
                $code = $LASTEXITCODE
                if (!$data) { $data = '000,,,,,0' }
                $seconds = [double]::Parse(($data -split ',')[-1], [CultureInfo]::InvariantCulture)
                $slow = $code -ne 0 -or $seconds -ge 1 -or $core -ne $previous
                $previous = $core
                [pscustomobject]@{ Show = $slow; Line = "$($start.ToString('HH:mm:ss.fff')),$label,$code,$data,$core" }
                $pause = 1000 - ((Get-Date) - $start).TotalMilliseconds
                if ($pause -gt 0) { Start-Sleep -Milliseconds ([int]$pause) }
            }
        }
    }
    Receive-Job -Job $jobs -Wait | ForEach-Object {
        Add-Content -Path $log -Value $_.Line -Encoding ASCII
        if ($_.Show) { Write-Host $_.Line }
    }
} finally {
    if ($jobs.Count) { $jobs | Remove-Job -Force }
    Write-Host "Log: $log"
}
