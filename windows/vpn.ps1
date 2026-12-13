# Lightweight mihomo VPN (TUN mode) for Windows PowerShell (zero external dependencies)
$script:VpnScriptPath = $PSCommandPath
$script:VpnBaseDir = if ($PSCommandPath) { Split-Path -Parent $PSCommandPath } else { Join-Path $HOME "Developments\mihomo-lite\windows" }
$script:VpnLoaded = $true
foreach ($__vpnMod in @("api", "presets", "config", "rules", "system")) {
    $__vpnModPath = Join-Path (Join-Path $script:VpnBaseDir "lib") "$__vpnMod.ps1"
    if (Test-Path $__vpnModPath) {
        . $__vpnModPath
    } else {
        Write-Host "Ошибка: не найден модуль $__vpnModPath" -ForegroundColor Red
        $script:VpnLoaded = $false
    }
}

function Import-VpnModules {
    return $script:VpnLoaded
}

function vpn {
    param(
        [Parameter(Position = 0)][string]$Action = "status",
        [Parameter(Position = 1)][string]$Arg = "",
        [Parameter(Position = 2, ValueFromRemainingArguments = $true)][string[]]$Rest = @()
    )

    if (-not (Import-VpnModules)) { return }

    $MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
    $MihomoBin = (Get-Command mihomo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue)
    if (-not $MihomoBin) {
        $MihomoBin = Join-Path $MihomoDir "mihomo.exe"
    }
    $CfgPath = Join-Path $MihomoDir "config.yaml"

    switch ($Action.ToLower()) {
        "on"      { Invoke-VpnOn -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -NoUpdate:($Arg -in @("--no-update", "-n")) }
        "off"     { Invoke-VpnOff }
        "restart" { Invoke-VpnRestart -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath }
        "status"  { Invoke-VpnStatus -MihomoDir $MihomoDir }
        "add" {
            if (-not $Arg) {
                Write-Host "Использование: vpn add <URL-подписки>" -ForegroundColor Yellow
                return
            }
            $selectedPreset = ""
            $presetFile = Join-Path $MihomoDir "preset.txt"
            if (-not (Test-Path $presetFile) -and -not (Test-Path (Join-Path $MihomoDir "subscription.url"))) {
                Write-Host ""
                Write-Host "Выберите набор правил маршрутизации:"
                Write-Host "  1) smart-ru — готовый пресет (.ru напрямую, YouTube/Discord/TG/AI через VPN, реклама/торренты) [по умолчанию]"
                Write-Host "  2) custom   — минимальная база для своих правил (только .ru напрямую, остальное настраиваете через vpn rule add)"
                Write-Host "  3) provider — правила из самой подписки как есть"
                $pChoice = (Read-Host "Выбор [1/2/3]").Trim()
                switch ($pChoice) {
                    { $_ -in @("2", "custom") }   { $selectedPreset = "custom" }
                    { $_ -in @("3", "provider") } { $selectedPreset = "provider" }
                    default                       { $selectedPreset = "smart-ru" }
                }
            }
            Update-MihomoConfigAndReload -MihomoDir $MihomoDir -MihomoBin $MihomoBin -NewUrl $Arg -NewPreset $selectedPreset | Out-Null
        }
        "update" {
            if (-not (Test-Path (Join-Path $MihomoDir "subscription.url"))) {
                Write-Host "Ошибка: подписка не настроена. Сначала выполните: vpn add <URL>" -ForegroundColor Red
                return
            }
            Update-MihomoConfigAndReload -MihomoDir $MihomoDir -MihomoBin $MihomoBin | Out-Null
        }
        "preset" {
            if (-not $Arg) {
                $cur = Get-VpnPreset -MihomoDir $MihomoDir
                Write-Host "Текущий пресет: $cur"
                Write-Host "Доступно: smart-ru, custom, provider"
                Write-Host "Переключить: vpn preset <имя>"
                return
            }
            $p = $Arg.ToLower()
            if ($p -notin @("smart-ru", "custom", "provider")) {
                Write-Host "Неизвестный пресет: $Arg (доступно: smart-ru, custom, provider)" -ForegroundColor Red
                return
            }
            if (Test-Path (Join-Path $MihomoDir "subscription.url")) {
                if (-not (Update-MihomoConfigAndReload -MihomoDir $MihomoDir -MihomoBin $MihomoBin -NewPreset $p)) { return }
            } else {
                Set-VpnPreset -MihomoDir $MihomoDir -Preset $p
            }
            Write-Host "Пресет переключён на: $p" -ForegroundColor Green
        }
        "mode" {
            if (-not $Arg) {
                try {
                    $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -TimeoutSec 2
                    Write-Host "Текущий режим: $($cfg.mode) (доступно: rule, global, direct)"
                } catch {
                    Write-Host "API 127.0.0.1:9090 недоступен" -ForegroundColor Red
                }
                return
            }
            $m = $Arg.ToLower()
            if ($m -notin @("rule", "global", "direct")) {
                Write-Host "Неизвестный режим: $Arg (доступно: rule, global, direct)" -ForegroundColor Red
                return
            }
            Set-VpnMode -MihomoDir $MihomoDir -Mode $m
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                try {
                    Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -Method "Patch" -Body (@{ mode = $m } | ConvertTo-Json -Compress) -TimeoutSec 2 | Out-Null
                    try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -Method "Delete" -TimeoutSec 2 | Out-Null } catch {}
                    Write-Host "Режим переключён на: $m" -ForegroundColor Green
                } catch {
                    Write-Host "Не удалось переключить режим через API" -ForegroundColor Red
                }
            } else {
                Write-Host "Режим сохранён: $m (применится при запуске)" -ForegroundColor Green
            }
        }
        "ping"                    { Invoke-VpnPing -MihomoDir $MihomoDir -Arg $Arg }
        "use"                     { Invoke-VpnUse -MihomoDir $MihomoDir -Arg $Arg -Rest $Rest }
        { $_ -in @("trace","logs") } { Invoke-VpnTrace -MihomoDir $MihomoDir -Arg $Arg }
        "doctor"                  { Invoke-VpnDoctor -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath }
        "ui" {
            $sec = Get-VpnSecret -MihomoDir $MihomoDir
            $uiUrl = if ($sec) { "http://127.0.0.1:9090/ui/#/setup?hostname=127.0.0.1&port=9090&secret=$sec&http=true" } else { "http://127.0.0.1:9090/ui/" }
            Start-Process $uiUrl
        }
        { $_ -in @("rule","rules") } { Invoke-VpnRuleCommand -MihomoDir $MihomoDir -MihomoBin $MihomoBin -Arg $Arg -Rest $Rest }
        "autostart"               { Invoke-VpnAutostart -MihomoDir $MihomoDir -MihomoBin $MihomoBin -Arg $Arg }
        "autoupdate"              { Invoke-VpnAutoupdate -MihomoDir $MihomoDir -MihomoBin $MihomoBin -Arg $Arg -Rest $Rest }
        "update-check"            { Invoke-VpnUpdateCheck -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -Arg $Arg }
        "tray"                    { Invoke-VpnTray -MihomoDir $MihomoDir -Arg $Arg -Rest $Rest }
        "upgrade"                 { Invoke-VpnUpgrade -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -Target $Arg }
        "uninstall"               { Invoke-VpnUninstall -MihomoDir $MihomoDir }
        { $_ -in @("help","-h","--help") } { Show-VpnHelp }
        default {
            Write-Host "Неизвестная команда: $Action" -ForegroundColor Red
            Show-VpnHelp
        }
    }
}

Register-ArgumentCompleter -CommandName vpn -ParameterName Action -ScriptBlock {
    param($cmd, $param, $wordToComplete)
    @("on","off","restart","status","add","update","ui","ping","use","mode","trace","doctor","preset","rule","autostart","autoupdate","update-check","tray","upgrade","uninstall","help") |
        Where-Object { $_ -like "$wordToComplete*" } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}
Register-ArgumentCompleter -CommandName vpn -ParameterName Arg -ScriptBlock {
    param($cmd, $param, $wordToComplete, $ast, $fakeBound)
    $list = switch ($fakeBound["Action"]) {
        "on"         { @("--no-update") }
        "preset"     { @("smart-ru","custom","provider") }
        "mode"       { @("rule","global","direct") }
        "rule"       { @("list","add","rm","edit","apply") }
        "rules"      { @("list","add","rm","edit","apply") }
        "autostart"    { @("on","off","status") }
        "autoupdate"   { @("on","off","status") }
        "update-check" { @("on","off","status") }
        "tray"       { @("on","off","status","autostart") }
        "upgrade"    { @("client","core") }
        default      { @() }
    }
    $list | Where-Object { $_ -like "$wordToComplete*" } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}
Register-ArgumentCompleter -CommandName vpn -ParameterName Rest -ScriptBlock {
    param($cmd, $param, $wordToComplete, $ast, $fakeBound)
    $list = if ($fakeBound["Action"] -eq "tray" -and $fakeBound["Arg"] -eq "autostart") {
        @("on","off","status")
    } else {
        @()
    }
    $list | Where-Object { $_ -like "$wordToComplete*" } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}
