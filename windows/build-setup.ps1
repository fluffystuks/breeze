param([string]$Script = "$PSScriptRoot\install.ps1", [switch]$Preview)
$ErrorActionPreference = 'Stop'
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$flags = if ($Preview) { '/define:DEVELOP' } else { '/define:STABLE' }
New-Item -ItemType Directory -Force -Path dist | Out-Null
& $compiler /nologo /target:winexe /platform:anycpu /optimize+ /codepage:65001 $flags `
    /out:dist/mihomo-lite-windows-setup.exe "/resource:$Script,install.ps1" "$PSScriptRoot\Setup.cs"
if ($LASTEXITCODE) { throw 'Windows setup build failed' }
