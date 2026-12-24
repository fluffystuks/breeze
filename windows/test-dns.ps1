# Exercise the embedded helper without invoking any Windows networking cmdlet.
$ErrorActionPreference = 'Stop'
$source = Get-Content -Raw -LiteralPath "$PSScriptRoot/../breeze-core/windows-dns.ps1"
$helper = [scriptblock]::Create($source.Replace('[void][Console]::In.ReadLine()', 'Wait-TestDisconnect'))
function Get-NetAdapter([switch]$IncludeHidden) {
    [pscustomobject]@{ InterfaceGuid = 'abc00000-0000-0000-0000-000000000001'; ifIndex = 7 }
}
function Test-Path($LiteralPath) { return $true }
function Get-ItemProperty($LiteralPath) {
    if ($LiteralPath -like '*Tcpip6*') { return @{NameServer='2001:db8::1,2001:db8::2'} }
    return @{NameServer=''}
}
function Get-DnsClientServerAddress($InterfaceIndex, $AddressFamily) {
    if ($InterfaceIndex -ne 7) { throw 'Unexpected interface' }
    $state[$AddressFamily]
}
function Set-DnsClientServerAddress($InputObject, $ServerAddresses, [switch]$ResetServerAddresses) {
    if ($ResetServerAddresses) { $InputObject.ServerAddresses = @('dhcp') }
    else { $InputObject.ServerAddresses = @($ServerAddresses) }
}
function Clear-DnsClientCache {}
function Wait-TestDisconnect {
    if ($state.IPv4.ServerAddresses[0] -ne '127.0.0.1' -or $state.IPv6.ServerAddresses[0] -ne '::1') {
        throw 'Loopback not configured'
    }
    if ($changed) { $state.IPv4.ServerAddresses = @('192.0.2.9') }
}
foreach ($changed in $false,$true) {
    $state = @{
        IPv4 = @{ServerAddresses=@('192.0.2.1')}
        IPv6 = @{ServerAddresses=@('2001:db8::1','2001:db8::2')}
    }
    & $helper
    $expected = if ($changed) { '192.0.2.9' } else { 'dhcp' }
    if (($state.IPv4.ServerAddresses -join ',') -ne $expected) { throw 'Wrong IPv4 rollback' }
    if (($state.IPv6.ServerAddresses -join ',') -ne '2001:db8::1,2001:db8::2') { throw 'Wrong IPv6 rollback' }
}
