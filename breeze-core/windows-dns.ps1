# The parent closes stdin on shutdown. Journal before touching each DNS family
# so another helper can recover even if this process is forcibly terminated.
$ErrorActionPreference = 'Stop'
$journal = 'HKLM:\SOFTWARE\mihomo-lite\BreezeDns'
function Read-DnsJournal {
    if (Test-Path -LiteralPath $journal) {
        $json = (Get-ItemProperty -LiteralPath $journal).Pending
        if ($json) { foreach ($item in (ConvertFrom-Json -InputObject $json)) { $item } }
    }
}
function Save-DnsJournal($entries) {
    if ($entries.Count) {
        if (!(Test-Path -LiteralPath $journal)) { [void](New-Item -Path $journal -Force) }
        $json = ConvertTo-Json -InputObject @($entries) -Compress -Depth 4
        [void](New-ItemProperty -LiteralPath $journal -Name Pending -PropertyType String -Value $json -Force)
    } else {
        Remove-ItemProperty -LiteralPath $journal -Name Pending
    }
}
function Restore-DnsJournal {
    $entries = @(Read-DnsJournal)
    if (!$entries.Count) { return }
    $adapters = @(Get-NetAdapter -IncludeHidden)
    $pending = @()
    $failed = $false
    foreach ($entry in $entries) {
        try {
            $nic = $adapters | Where-Object { ([guid]$_.InterfaceGuid) -eq [guid]$entry.Guid }
            if (!$nic) {
                # An unplugged adapter may return on a later run.
                $pending += $entry
                continue
            }
            $dns = Get-DnsClientServerAddress -InterfaceIndex $nic.ifIndex -AddressFamily $entry.Family
            if (!$dns) { throw 'DNS interface unavailable' }
            # A user or another network manager has taken ownership.
            if (($dns.ServerAddresses -join ',') -ne $entry.Local) { continue }
            if ($entry.Manual.Count) {
                Set-DnsClientServerAddress -InputObject $dns -ServerAddresses $entry.Manual
            } else {
                Set-DnsClientServerAddress -InputObject $dns -ResetServerAddresses
            }
        } catch {
            $pending += $entry
            $failed = $true
            [Console]::Error.WriteLine(('DNS restore failed for {0} {1}' -f $entry.Guid,$entry.Family))
        }
    }
    Save-DnsJournal $pending
    Clear-DnsClientCache
    if ($failed) { throw 'Windows DNS recovery incomplete' }
}

$mutex = [System.Threading.Mutex]::new($false, 'Global\mihomo-lite-BreezeDns')
$locked = $false
try {
    try { $locked = $mutex.WaitOne(5000) }
    catch [System.Threading.AbandonedMutexException] { $locked = $true }
    if (!$locked) { throw 'Another Breeze DNS helper is active' }
    Restore-DnsJournal
    if ($restoreOnly) { return }

    $changes = @(Read-DnsJournal)
    $routes = @(Get-NetRoute -PolicyStore ActiveStore | Where-Object {
        $_.DestinationPrefix -in '0.0.0.0/0','::/0'
    })
    $adapters = Get-NetAdapter -Physical | Where-Object { $_.Status -eq 'Up' }
    try {
        foreach ($adapter in $adapters) {
            $guid = ([guid]$adapter.InterfaceGuid).ToString('B')
            foreach ($family in 'IPv4','IPv6') {
                $service, $local, $prefix = if ($family -eq 'IPv4') {
                    'Tcpip','127.0.0.1','0.0.0.0/0'
                } else { 'Tcpip6','::1','::/0' }
                if (!($routes | Where-Object {
                    $_.InterfaceIndex -eq $adapter.ifIndex -and $_.DestinationPrefix -eq $prefix
                })) { continue }
                if ($changes | Where-Object { $_.Guid -eq $guid -and $_.Family -eq $family }) { continue }
                $path = 'HKLM:\SYSTEM\CurrentControlSet\Services\{0}\Parameters\Interfaces\{1}' -f $service,$guid
                if (!(Test-Path -LiteralPath $path)) { continue }
                $dns = Get-DnsClientServerAddress -InterfaceIndex $adapter.ifIndex -AddressFamily $family
                if (!$dns.ServerAddresses.Count -or ($dns.ServerAddresses -join ',') -eq $local) { continue }
                $manual = (Get-ItemProperty -LiteralPath $path).NameServer
                $changes += [pscustomobject]@{
                    Guid = $guid
                    Family = $family
                    Local = $local
                    Manual = @($manual -split '[,;\s]+' | Where-Object { $_ })
                }
                Save-DnsJournal $changes
                Set-DnsClientServerAddress -InputObject $dns -ServerAddresses $local
            }
        }
        Clear-DnsClientCache
        [Console]::Out.WriteLine('READY')
        [Console]::Out.Flush()
        [void][Console]::In.ReadLine()
    } finally { Restore-DnsJournal }
} finally {
    if ($locked) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
