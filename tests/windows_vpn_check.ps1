param(
    [string]$Vpn = 'vpn.exe',
    [ValidateSet('mihomo', 'meowz')]
    [string]$ExpectCore = 'meowz',
    [switch]$ExpectFakeIp
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'Run this script on Windows.'
}

$version = & $Vpn version
if ($LASTEXITCODE -ne 0) { throw 'Could not read the client version.' }
$version

# "vpn core" prints the managed, preferred and observed core in that order.
# Extract their ASCII names without depending on the console code page.
$status = @(& $Vpn core)
if ($LASTEXITCODE -ne 0) { throw 'Could not read the core status.' }
$status
$cores = @(
    foreach ($line in $status) {
        if ($line -match ': (mihomo|meowz)$') { $Matches[1] }
    }
)
if ($cores.Count -ne 3 -or $cores[0] -ne $ExpectCore -or $cores[2] -ne $ExpectCore) {
    throw "Start the VPN with $ExpectCore and run the check again."
}

$failures = 0
foreach ($site in @('ya.ru', 'www.gstatic.com', 'www.youtube.com', 'discord.com', 'telegram.org', 'gemini.google.com')) {
    $result = & curl.exe -q --ipv4 --noproxy '*' --silent --show-error --head --connect-timeout 5 --max-time 10 --output NUL --write-out '%{http_code} %{remote_ip}' "https://$site/"
    if ($LASTEXITCODE -eq 0) {
        Write-Host "[OK] $site HTTP $result"
    } else {
        Write-Host "[FAIL] $site HTTPS request failed."
        $failures++
    }
}

if ($ExpectFakeIp) {
    foreach ($tcp in @($false, $true)) {
        $transport = if ($tcp) { 'TCP' } else { 'DNS default transport' }
        $query = "vpn-check-$([guid]::NewGuid().ToString('N')).example.com."
        try {
            $records = Resolve-DnsName -Name $query -Type A -Server '192.0.2.53' -DnsOnly -NoHostsFile -QuickTimeout -TcpOnly:$tcp
            $address = $records | Where-Object {
                $_.PSObject.Properties['IPAddress'] -and $_.IPAddress -match '^198\.(18|19)\.\d+\.\d+$'
            } | Select-Object -First 1 -ExpandProperty IPAddress
            if (-not $address) { throw 'No Fake-IP in 198.18.0.0/15.' }
            Write-Host "[OK] $transport Fake-IP $address"
        } catch {
            Write-Host "[FAIL] $transport $($_.Exception.Message)"
            $failures++
        }
    }
}
Write-Host "Failures: $failures"
Write-Host 'Check the matched rule, group and outbound in the tray while each connection is active.'
if ($failures -ne 0) { exit 1 }
