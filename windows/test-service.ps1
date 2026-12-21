# Run only on a disposable Windows runner. The dummy core has no network code.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Expected a disposable GitHub runner'
}
$profileDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'mihomo'
if ((Test-Path -LiteralPath $profileDir) -or (Get-Service mihomo-lite -ErrorAction SilentlyContinue)) {
    throw 'Unexpected existing installation'
}
$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$files = @{}
$installed = $false
$setup = [scriptblock]::Create((Get-Content -Raw -LiteralPath "$PSScriptRoot/service.ps1"))
New-Item -ItemType Directory -Path $profileDir | Out-Null
try {
    New-Item -ItemType Directory -Path "$profileDir\meowz" | Out-Null
    $stub = @'
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    assert_eq!(args.len(), 5);
    assert_eq!(args[1], "-d");
    assert_eq!(args[3], "-f");
    let home = std::path::Path::new(&args[2]);
    assert_eq!(home.join("config.yaml"), std::path::PathBuf::from(&args[4]));
    std::fs::write(home.join("ready"), "ok").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(60));
}
'@
    Set-Content -LiteralPath "$profileDir/stub.rs" -Value $stub -Encoding ASCII
    rustc --edition 2021 -Copt-level=z -Cpanic=abort "$PSScriptRoot/launcher.rs" -o "$profileDir/vpn-launcher.exe"
    if ($LASTEXITCODE) { throw 'Launcher build failed' }
    rustc --edition 2021 "$profileDir/stub.rs" -o "$profileDir/mihomo.exe"
    if ($LASTEXITCODE) { throw 'Stub build failed' }
    Copy-Item "$profileDir/mihomo.exe" "$profileDir/meowz.exe"
    foreach ($file in 'vpn-launcher.exe','mihomo.exe','meowz.exe') {
        $files[$file] = (Get-FileHash -LiteralPath "$profileDir/$file").Hash
    }
    $remove = $false
    & $setup
    $installed = $true
    # Exercise the protected copy with a different offline executable and a dummy DLL.
    $next = $stub.Replace('home.join("ready"), "ok"', 'home.join("ready"), "updated"')
    Set-Content -LiteralPath "$profileDir/stub.rs" -Value $next -Encoding ASCII
    rustc --edition 2021 "$profileDir/stub.rs" -o "$profileDir/meowz.exe"
    if ($LASTEXITCODE) { throw 'Replacement stub build failed' }
    Set-Content -LiteralPath "$profileDir/wintun.dll" -Value 'offline stub' -Encoding ASCII
    $hashes = @{}
    foreach ($file in 'meowz.exe','wintun.dll') {
        $hashes[$file] = (Get-FileHash -LiteralPath "$profileDir/$file").Hash
    }
    $update = [scriptblock]::Create((Get-Content -Raw -LiteralPath "$PSScriptRoot/update-service-meowz.ps1"))
    & $update
    foreach ($core in 'mihomo','meowz') {
        $dir = if ($core -eq 'meowz') { "$profileDir/meowz" } else { $profileDir }
        Set-Content -LiteralPath "$dir/config.yaml" -Value 'tun: {enable: false}'
        $svc = Get-Service mihomo-lite
        $svc.Start([string[]]@($core))
        $svc.WaitForStatus('Running',[TimeSpan]::FromSeconds(15))
        for ($i=0; $i -lt 50 -and !(Test-Path "$dir/ready"); $i++) { Start-Sleep -Milliseconds 100 }
        if (!(Test-Path "$dir/ready")) { throw "Wrong profile for $core" }
        if ($core -eq 'meowz' -and [IO.File]::ReadAllText("$dir/ready") -ne 'updated') {
            throw 'Service started the previous executable'
        }
        $servicePid = (Get-CimInstance Win32_Service -Filter "Name='mihomo-lite'").ProcessId
        $before = Get-Process -Id $servicePid
        $cpu = $before.TotalProcessorTime
        Start-Sleep -Seconds 2
        $after = Get-Process -Id $servicePid
        Write-Host ("SCM host ({0} stub): {1:N2} MiB private, {2:N2} MiB working set, {3:N1} ms CPU in 2 s" -f $core, ($after.PrivateMemorySize64/1MB), ($after.WorkingSet64/1MB), ($after.TotalProcessorTime-$cpu).TotalMilliseconds)
        $svc.Stop()
        $svc.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(15))
        if (Get-Process -Name $core -ErrorAction SilentlyContinue) { throw 'Core still running' }
        $svc.Dispose()
    }
} finally {
    if ($installed) {
        Stop-Service -Name mihomo-lite -ErrorAction SilentlyContinue
        $remove = $true
        & $setup
    }
    Remove-Item -LiteralPath $profileDir -Recurse -Force
}
