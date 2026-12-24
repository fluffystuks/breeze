# Embedded by the Windows core. EOF on the private pipe also covers a crashed parent.
$ErrorActionPreference = 'Stop'
$changes = @()
$failed = $false
try {
    $adapters = Get-NetAdapter -IncludeHidden
    foreach ($adapter in $adapters) {
        $guid = ([guid]$adapter.InterfaceGuid).ToString('B')
        foreach ($family in 'IPv4','IPv6') {
            $service, $local = if ($family -eq 'IPv4') { 'Tcpip','127.0.0.1' } else { 'Tcpip6','::1' }
            $path = "HKLM:\SYSTEM\CurrentControlSet\Services\$service\Parameters\Interfaces\$guid"
            if (!(Test-Path -LiteralPath $path)) { continue }
            $dns = Get-DnsClientServerAddress -InterfaceIndex $adapter.ifIndex -AddressFamily $family -ErrorAction SilentlyContinue
            if (!$dns.ServerAddresses.Count -or ($dns.ServerAddresses -join ',') -eq $local) { continue }
            $manual = (Get-ItemProperty -LiteralPath $path).NameServer
            $changes += [pscustomobject]@{
                Guid = $guid
                Family = $family
                Local = $local
                Manual = @($manual -split '[,;\s]+' | Where-Object { $_ })
            }
            Set-DnsClientServerAddress -InputObject $dns -ServerAddresses $local
        }
    }
    Clear-DnsClientCache
    [Console]::Out.WriteLine('READY')
    [Console]::Out.Flush()
    [void][Console]::In.ReadLine()
} finally {
    foreach ($change in $changes) {
        try {
            $nic = Get-NetAdapter -IncludeHidden | Where-Object { ([guid]$_.InterfaceGuid) -eq [guid]$change.Guid }
            if (!$nic) { continue }
            $dns = Get-DnsClientServerAddress -InterfaceIndex $nic.ifIndex -AddressFamily $change.Family
            if (($dns.ServerAddresses -join ',') -ne $change.Local) { continue }
            if ($change.Manual.Count) {
                Set-DnsClientServerAddress -InputObject $dns -ServerAddresses $change.Manual
            } else {
                Set-DnsClientServerAddress -InputObject $dns -ResetServerAddresses
            }
        } catch { $failed = $true }
    }
    Clear-DnsClientCache
}
if ($failed) { exit 1 }
