$ErrorActionPreference = 'Stop'
$dist = (Resolve-Path -LiteralPath 'dist').Path
$scanner = Join-Path $env:ProgramFiles 'Windows Defender\MpCmdRun.exe'
$files = @('mihomo-lite-windows-setup.exe')
foreach ($arch in 'amd64', 'arm64') {
    $client = "mihomo-lite-windows-$arch.exe"
    $files += $client, "$client.meowz.zip"
}

# The Defender service may restart during a platform update on a fresh VM.
# Use the native updater and allow the service to reconnect before scanning.
foreach ($attempt in 1..3) {
    try {
        Start-Service WinDefend -ErrorAction Stop
        & $scanner -SignatureUpdate -MMPC
        if ($LASTEXITCODE -ne 0) { throw "Signature update failed (exit $LASTEXITCODE)" }
        $status = Get-MpComputerStatus -ErrorAction Stop
        break
    } catch {
        if ($attempt -eq 3) { throw }
        Write-Warning $_.Exception.Message
        Start-Sleep -Seconds 15
    }
}
if (!$status.AntivirusEnabled -or !$status.AMServiceEnabled -or
    !$status.AntivirusSignatureVersion -or $status.DefenderSignaturesOutOfDate) {
    throw 'Microsoft Defender is unavailable or out of date'
}
Write-Host "Defender engine $($status.AMEngineVersion), signatures $($status.AntivirusSignatureVersion)"

foreach ($name in $files) {
    $path = Join-Path $dist $name
    $before = (Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash
    if (!$before) { throw "Cannot read $name" }
    Write-Host "$name SHA256 $before"
    # Report detections without cleaning the artifact. Custom scans in this
    # mode include archives and ignore exclusions. Normal protection stays on.
    & $scanner -Scan -ScanType 3 -File $path -DisableRemediation
    if ($LASTEXITCODE -ne 0) { throw "Defender scan failed for $name (exit $LASTEXITCODE)" }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash -ne $before) {
        throw "Artifact changed during scan: $name"
    }
}
