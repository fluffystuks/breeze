# Run from the Flowseal zapret directory, then restart zapret and Discord.
param([string]$ZapretDir = '.', [switch]$Undo)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $ZapretDir).ProviderPath
$file = Join-Path $root 'lists/ipset-exclude-user.txt'
$backup = "$file.mihomo-lite.bak"
# Match PRESET_DNS_YAML in src/config/profile.rs.
$range = '198.18.0.0/16'
$suffix = "`r`n$range`r`n"
$utf8 = [Text.UTF8Encoding]::new($false, $true)
if (!(Test-Path -LiteralPath $file -PathType Leaf)) {
    throw 'Missing lists/ipset-exclude-user.txt. Check the zapret directory and version.'
}
$bytes = [IO.File]::ReadAllBytes($file)
$content = $utf8.GetString($bytes)
if ($content.Contains([char]0)) { throw 'Expected a UTF-8 list.' }
if ($Undo) {
    $original = [IO.File]::ReadAllBytes($backup)
    if ($content -cne ($utf8.GetString($original) + $suffix)) {
        throw 'List changed since installation. Review the backup before restoring.'
    }
    [IO.File]::Copy($backup, $file, $true)
    [IO.File]::Delete($backup)
} else {
    $profiles = Get-ChildItem -LiteralPath $root -Filter '*.bat' -File |
        Select-String -Pattern '--ipset-exclude=[^\r\n]*ipset-exclude-user\.txt' -List
    if (!$profiles) { throw 'No batch profile uses the user IP exclusion list.' }
    if ($content.TrimStart([char]0xfeff).Split("`n").Trim() -contains $range) {
        Write-Host 'Already excluded.'
        return
    }
    [IO.File]::Copy($file, $backup, $false)
    [IO.File]::AppendAllText($file, $suffix, $utf8)
}
Write-Host 'Restart zapret and Discord. Use a profile that reads ipset-exclude-user.txt.'
