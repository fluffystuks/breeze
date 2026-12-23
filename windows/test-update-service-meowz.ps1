# Test only disposable copies. Never read or modify the installed Windows service.
$ErrorActionPreference = 'Stop'
$base = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N'))
$profileDir = Join-Path $base 'profile'
$mockRoot = Join-Path $base 'service'
[IO.Directory]::CreateDirectory($profileDir) | Out-Null
[IO.Directory]::CreateDirectory($mockRoot) | Out-Null
try {
    $source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'update-service-meowz.ps1')
    $body = $source.Substring($source.IndexOf('$stage ='))
    if ($body -match 'ProgramFiles|Get-Service') { throw 'Unexpected installation access' }
    $update = [scriptblock]::Create('$root = $mockRoot' + [Environment]::NewLine + $body)
    $hashes = @{}
    foreach ($name in 'wintun.dll','meowz.exe') {
        $path = Join-Path $profileDir $name
        [IO.File]::WriteAllText($path, "new $name")
        $hashes[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
        [IO.File]::WriteAllText((Join-Path $mockRoot $name), "old $name")
    }
    $exe = Join-Path $mockRoot 'meowz.exe'
    $dll = Join-Path $mockRoot 'wintun.dll'
    $hash = $hashes['meowz.exe']
    $hashes['meowz.exe'] = 'bad'
    $failed = $false
    try { & $update } catch { $failed = $true }
    if (!$failed -or [IO.File]::ReadAllText($dll) -ne 'old wintun.dll') { throw 'Accepted modified package' }
    $hashes['meowz.exe'] = $hash
    # Force the second move to fail after Wintun was replaced.
    [IO.File]::Delete($exe)
    [IO.Directory]::CreateDirectory($exe) | Out-Null
    $failed = $false
    try { & $update } catch { $failed = $true }
    if (!$failed -or [IO.File]::ReadAllText($dll) -ne 'old wintun.dll') { throw 'Rollback failed' }
    [IO.Directory]::Delete($exe)
    [IO.File]::WriteAllText($exe, 'old meowz.exe')
    & $update
    if ([IO.File]::ReadAllText($exe) -ne 'new meowz.exe' -or
        [IO.File]::ReadAllText($dll) -ne 'new wintun.dll') { throw 'Update failed' }
    Write-Output 'Service package tests passed'
} finally {
    Remove-Item -Recurse -Force -LiteralPath $base
}
