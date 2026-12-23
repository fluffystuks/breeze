# The client has verified the release archive and pinned both file hashes.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'mihomo-lite'
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
if ([IO.File]::ReadAllText((Join-Path $root 'owner.txt')) -ne $sid -or
    [IO.File]::ReadAllText((Join-Path $root 'profile.txt')) -ne $profileDir) {
    throw 'Unexpected service owner or profile'
}
if ((Get-Service -Name 'mihomo-lite').Status -ne 'Stopped') { throw 'Service is running' }
$stage = Join-Path $root ([guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($stage) | Out-Null
$done = @()
$cleanup = $true
try {
    foreach ($name in 'wintun.dll','meowz.exe') {
        $copy = Join-Path $stage $name
        [IO.File]::Copy((Join-Path $profileDir $name), $copy)
        if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -ne $hashes[$name]) {
            throw 'Release file changed'
        }
    }
    foreach ($name in 'wintun.dll','meowz.exe') {
        $dest = Join-Path $root $name
        $copy = Join-Path $stage $name
        if ([IO.File]::Exists($dest)) {
            [IO.File]::Replace($copy, $dest, "$copy.old")
        } else {
            [IO.File]::Move($copy, $dest)
        }
        $done += $name
    }
} catch {
    $cleanup = $false
    foreach ($name in $done) {
        $dest = Join-Path $root $name
        $old = Join-Path $stage "$name.old"
        if ([IO.File]::Exists($old)) { [IO.File]::Replace($old, $dest, "$old.failed") }
        else { [IO.File]::Delete($dest) }
    }
    $cleanup = $true
    throw
} finally {
    if ($cleanup) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
