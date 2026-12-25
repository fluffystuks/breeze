# No real registry, adapter or DNS writes. Exercise the embedded helper.
$ErrorActionPreference = 'Stop'
$source = Get-Content -Raw -LiteralPath "$PSScriptRoot/../breeze-core/windows-dns.ps1"
$source = $source.Replace('Global\mihomo-lite-BreezeDns', "TestBreezeDns-$PID")
$helper = [scriptblock]::Create($source.Replace('[void][Console]::In.ReadLine()', 'Wait-TestDisconnect'))
$store = @{}
$restoreOnly = $false
$primary = [pscustomobject]@{ InterfaceGuid = 'abc00000-0000-0000-0000-000000000001'; ifIndex = 7; Status = 'Up' }
function Get-NetAdapter([switch]$IncludeHidden, [switch]$Physical) {
    if (!$Physical -and !$IncludeHidden) { throw 'Unscoped adapter enumeration' }
    if (!$store.missing) { $primary }
    foreach ($index in 8,9,10) {
        if ($index -eq 10 -and !$IncludeHidden) { continue }
        $status = if ($index -eq 8) { 'Down' } else { 'Up' }
        [pscustomobject]@{ InterfaceGuid = [guid]::NewGuid(); ifIndex = $index; Status = $status }
    }
}
function Get-NetRoute($PolicyStore) {
    if ($PolicyStore -ne 'ActiveStore') { throw 'Unexpected route table' }
    foreach ($index in 7,8,10) {
        [pscustomobject]@{ InterfaceIndex = $index; DestinationPrefix = '0.0.0.0/0' }
        if (!$v4Only) { [pscustomobject]@{ InterfaceIndex = $index; DestinationPrefix = '::/0' } }
    }
}
function Test-Path($LiteralPath) { return $true }
function Get-ItemProperty($LiteralPath) {
    if ($LiteralPath -eq $journal) { return $store }
    if ($LiteralPath -like '*Tcpip6*') { return @{NameServer='2001:db8::1,2001:db8::2'} }
    return @{NameServer=''}
}
function New-ItemProperty($LiteralPath,$Name,$PropertyType,$Value,[switch]$Force) {
    if ($LiteralPath -ne $journal -or $Name -ne 'Pending') { throw 'Unexpected registry write' }
    if ($store.failWrite) { throw 'journal write failed' }
    $store.Pending = $Value
}
function Remove-ItemProperty($LiteralPath,$Name) { $store.Remove($Name) }
function Get-DnsClientServerAddress($InterfaceIndex, $AddressFamily) {
    if ($InterfaceIndex -ne 7) { throw 'Unexpected interface' }
    $state[$AddressFamily]
}
function Set-DnsClientServerAddress($InputObject, $ServerAddresses, [switch]$ResetServerAddresses) {
    if (!$store.Pending) { throw 'Missing journal before DNS write' }
    if ($store.failReset -and $ResetServerAddresses) { throw 'DHCP temporarily unavailable' }
    if ($store.failIPv6 -and $ServerAddresses -eq '::1') { throw 'IPv6 setup failed' }
    if ($ResetServerAddresses) { $InputObject.ServerAddresses = @('dhcp') }
    else { $InputObject.ServerAddresses = @($ServerAddresses) }
}
function Clear-DnsClientCache {}
function Wait-TestDisconnect {
    $expected6 = if ($v4Only) { '2001:db8::1' } else { '::1' }
    if ($state.IPv4.ServerAddresses[0] -ne '127.0.0.1' -or $state.IPv6.ServerAddresses[0] -ne $expected6) {
        throw 'Incorrect adapter or family selection'
    }
    $store.snapshot = $store.Pending
    if ($changed) { $state.IPv4.ServerAddresses = @('192.0.2.9') }
    if ($disconnect) { $store.missing = $true }
}
$disconnect = $false
foreach ($v4Only in $true,$false) {
    foreach ($changed in $false,$true) {
        $state = @{
            IPv4 = @{ServerAddresses=@('192.0.2.1')}
            IPv6 = @{ServerAddresses=@('2001:db8::1','2001:db8::2')}
        }
        & $helper
        $expected = if ($changed) { '192.0.2.9' } else { 'dhcp' }
        if (($state.IPv4.ServerAddresses -join ',') -ne $expected) { throw 'Wrong IPv4 rollback' }
        if (($state.IPv6.ServerAddresses -join ',') -ne '2001:db8::1,2001:db8::2') { throw 'Wrong IPv6 rollback' }
        if ($store.Pending) { throw 'Stale journal' }
    }
}
# Simulate a killed helper: restore from the saved journal alone.
$restoreOnly = $true
$store.Pending = $store.snapshot
$state.IPv4.ServerAddresses = @('127.0.0.1')
$state.IPv6.ServerAddresses = @('::1')
& $helper
if ($store.Pending -or $state.IPv4.ServerAddresses[0] -ne 'dhcp' -or $state.IPv6.ServerAddresses.Count -ne 2) {
    throw 'Crash recovery failed'
}
$changed = $false
$disconnect = $true
$restoreOnly = $false
& $helper
if (!$store.Pending) { throw 'Lost disconnected adapter' }
$store.missing = $false
$restoreOnly = $true
& $helper
if ($store.Pending -or $state.IPv4.ServerAddresses[0] -ne 'dhcp') { throw 'Reattach recovery failed' }
$disconnect = $false
$restoreOnly = $false
$store.failIPv6 = $true
try { & $helper; throw 'Partial setup failure ignored' } catch {
    if ($_.Exception.Message -ne 'IPv6 setup failed') { throw }
}
if ($store.Pending -or $state.IPv4.ServerAddresses[0] -ne 'dhcp') { throw 'Partial setup not rolled back' }
$store.failIPv6 = $false
$store.failReset = $true
try { & $helper; throw 'Restore failure ignored' } catch {
    if ($_.Exception.Message -ne 'Windows DNS recovery incomplete') { throw }
}
$remaining = @(ConvertFrom-Json -InputObject $store.Pending)
if ($remaining.Count -ne 1 -or $remaining[0].Family -ne 'IPv4' -or $state.IPv6.ServerAddresses.Count -ne 2) {
    throw 'Wrong journal after partial recovery'
}
$store.failReset = $false
$restoreOnly = $true
& $helper
if ($store.Pending -or $state.IPv4.ServerAddresses[0] -ne 'dhcp') { throw 'Recovery retry failed' }
$restoreOnly = $false
$store.failWrite = $true
try { & $helper; throw 'Journal failure ignored' } catch {
    if ($_.Exception.Message -ne 'journal write failed') { throw }
}
if ($state.IPv4.ServerAddresses[0] -ne 'dhcp') { throw 'Changed DNS before journal write' }
Write-Output 'DNS recovery tests passed'
