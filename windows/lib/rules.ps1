# mihomo-lite: custom rule validation, group resolution, and rule CLI commands

function Resolve-VpnRule {
    param(
        [string]$MihomoDir,
        [string]$Arg1,
        [string]$Arg2 = ""
    )
    if ($Arg1 -match "[\r\n]" -or $Arg2 -match "[\r\n]") { return $null }
    $Arg1 = $Arg1.Trim()
    $Arg2 = $Arg2.Trim()

    if (-not $Arg2) {
        if ($Arg1 -match "^(DOMAIN|DOMAIN-SUFFIX|DOMAIN-KEYWORD|DOMAIN-REGEX|IP-CIDR|IP-CIDR6|SRC-IP-CIDR|GEOIP|GEOSITE|PROCESS-NAME|PROCESS-NAME-REGEX|DST-PORT|SRC-PORT|RULE-SET|MATCH|AND|OR|NOT),[^;#]+$") {
            return $Arg1
        }
        return $null
    }

    $cfgPath = Join-Path $MihomoDir "config.yaml"
    $cfgText = if (Test-Path $cfgPath) { [System.IO.File]::ReadAllText($cfgPath, [System.Text.UTF8Encoding]::new($false)) } else { "" }
    $mainGroup = if ($cfgText -match "name:\s*Зарубежные сайты") { "Зарубежные сайты" } else { "PROXY" }

    $target = switch ($Arg1.ToLower()) {
        { $_ -in @("direct", "dir", "ru") }    { "DIRECT" }
        { $_ -in @("vpn", "proxy") }           { $mainGroup }
        { $_ -in @("block", "reject", "ads") } { "REJECT" }
        { $_ -in @("youtube", "yt") }          { if ($cfgText -match "name:\s*📺 YouTube") { "📺 YouTube" } else { $mainGroup } }
        { $_ -in @("discord", "ds") }          { if ($cfgText -match "name:\s*Discord") { "Discord" } else { $mainGroup } }
        { $_ -in @("telegram", "tg") }         { if ($cfgText -match "name:\s*Telegram") { "Telegram" } else { $mainGroup } }
        "ai"                                   { if ($cfgText -match "name:\s*AI") { "AI" } else { $mainGroup } }
        { $_ -in @("games", "game") }          { if ($cfgText -match "name:\s*🎮 Игры") { "🎮 Игры" } else { $mainGroup } }
        "torrent"                              { if ($cfgText -match "name:\s*🧲 Торрент") { "🧲 Торрент" } else { "DIRECT" } }
        default {
            if ($Arg1 -match "[,;#]") { return $null }
            $Arg1
        }
    }

    $val = $Arg2
    if ($val -notmatch "^\d{1,3}(\.\d{1,3}){3}/\d{1,2}$") {
        $val = $val -replace "^https?://", ""
        $val = ($val -split "/")[0]
        $val = ($val -split ":")[0]
        $val = $val.TrimStart(".")
    }

    # Convert IDN (e.g. .рф) to Punycode
    if ($val -match "[^\x00-\x7F]") {
        try {
            $idn = New-Object System.Globalization.IdnMapping
            $val = $idn.GetAscii($val)
        } catch { return $null }
    }

    # Strict IPv4 / CIDR validation
    if ($val -match "^(\d{1,3}(?:\.\d{1,3}){3})(?:/(\d{1,2}))?$") {
        $ipPart = $Matches[1]
        $prefix = if ($Matches[2]) { [int]$Matches[2] } else { 32 }
        $parsedIp = $null
        if (-not [System.Net.IPAddress]::TryParse($ipPart, [ref]$parsedIp) -or $parsedIp.AddressFamily -ne [System.Net.Sockets.AddressFamily]::InterNetwork -or $prefix -lt 0 -or $prefix -gt 32) {
            return $null
        }
        return "IP-CIDR,$ipPart/$prefix,$target,no-resolve"
    }

    # Strict domain validation
    if ($val -like "*.*") {
        if ($val -match "^([a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?\.)+[a-zA-Z0-9-]{2,63}$") {
            return "DOMAIN-SUFFIX,$val,$target"
        }
        return $null
    }

    # Strict keyword validation
    if ($val -match "^[a-zA-Z0-9_-]{2,64}$") {
        return "DOMAIN-KEYWORD,$val,$target"
    }
    return $null
}

function Resolve-VpnGroupName {
    param($Proxies, [string]$Requested = "")
    $aliases = @{
        "yt" = "📺 YouTube"; "youtube" = "📺 YouTube"
        "ds" = "Discord"; "discord" = "Discord"
        "tg" = "Telegram"; "telegram" = "Telegram"
        "ai" = "AI"; "games" = "🎮 Игры"; "game" = "🎮 Игры"
        "ru" = "Российские сайты"; "torrent" = "🧲 Торрент"
    }
    $g = if ($Requested) {
        $lk = $Requested.ToLower()
        if ($aliases.ContainsKey($lk)) { $aliases[$lk] } else { $Requested }
    } else { "" }

    if ($g -and $Proxies.PSObject.Properties[$g]) { return $g }
    if ($Proxies.PSObject.Properties["Зарубежные сайты"]) { return "Зарубежные сайты" }
    if ($Proxies.PSObject.Properties["PROXY"]) { return "PROXY" }
    foreach ($p in $Proxies.PSObject.Properties) {
        if ($p.Value.type -eq "Selector" -and $p.Name -ne "GLOBAL" -and $p.Value.all) {
            return $p.Name
        }
    }
    return "GLOBAL"
}

function Invoke-VpnRuleCommand {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$Arg = "", [string[]]$Rest = @())
    $CfgPath = Join-Path $MihomoDir "config.yaml"
    $RulesFile = Join-Path $MihomoDir "custom-rules.txt"
    $SubCmd = if ($Arg) { $Arg.ToLower() } else { "list" }
    $RuleArg1 = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
    $RuleArg2 = if ($Rest.Count -gt 1) { $Rest[1] } else { "" }
    switch ($SubCmd) {
        "add" {
            if (-not $RuleArg1) {
                Write-Host "Примеры:"
                Write-Host "  vpn rule add direct sberbank.ru"
                Write-Host "  vpn rule add vpn chatgpt.com"
                Write-Host "  vpn rule add block ads.example.com"
                Write-Host '  vpn rule add "DOMAIN-SUFFIX,example.com,DIRECT"'
                return
            }
            $resolved = Resolve-VpnRule -MihomoDir $MihomoDir -Arg1 $RuleArg1 -Arg2 $RuleArg2
            if (-not $resolved) {
                Write-Host "Ошибка: некорректный домен, IP/CIDR или формат правила." -ForegroundColor Red
                Write-Host "Примеры: vpn rule add direct sberbank.ru | vpn rule add vpn 1.2.3.4"
                return
            }
            $utf8 = [System.Text.UTF8Encoding]::new($false)
            New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
            $hadFile = Test-Path $RulesFile
            $oldContent = if ($hadFile) { [System.IO.File]::ReadAllText($RulesFile, $utf8) } else { "" }
            $prefix = if ($oldContent.Length -gt 0 -and -not $oldContent.EndsWith("`n")) { "`n" } else { "" }
            [System.IO.File]::AppendAllText($RulesFile, "$prefix$resolved`n", $utf8)
            Write-Host "Проверяю правило: $resolved"
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if (-not $ok) {
                if ($hadFile) {
                    [System.IO.File]::WriteAllText($RulesFile, $oldContent, $utf8)
                } else {
                    Remove-Item $RulesFile -Force -ErrorAction SilentlyContinue
                }
                Write-Host "Правило откачено из $RulesFile" -ForegroundColor Yellow
                return
            }
            Write-Host "Правило добавлено: $resolved" -ForegroundColor Green
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            }
        }
        { $_ -in @("rm", "remove", "del") } {
            if (-not $RuleArg1) {
                Write-Host "Использование: vpn rule rm <номер_строки|подстрока>"
                return
            }
            if (-not (Test-Path $RulesFile)) {
                Write-Host "Кастомных правил нет ($RulesFile)"
                return
            }
            $utf8 = [System.Text.UTF8Encoding]::new($false)
            $lines = @([System.IO.File]::ReadAllLines($RulesFile, $utf8))
            $newLines = @()
            if ($RuleArg1 -match "^\d+$") {
                $idx = [int]$RuleArg1
                for ($i = 0; $i -lt $lines.Count; $i++) {
                    if (($i + 1) -ne $idx) { $newLines += $lines[$i] }
                }
            } else {
                $newLines = @($lines | Where-Object { $_ -notlike "*$RuleArg1*" })
            }
            if ($newLines.Count -eq $lines.Count) {
                Write-Host "Совпадений не найдено: $RuleArg1" -ForegroundColor Yellow
                return
            }
            [System.IO.File]::WriteAllLines($RulesFile, [string[]]$newLines, [System.Text.UTF8Encoding]::new($false))
            Write-Host "Правило удалено" -ForegroundColor Green
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            }
        }
        "edit" {
            $utf8 = [System.Text.UTF8Encoding]::new($false)
            New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
            if (-not (Test-Path $RulesFile)) { [System.IO.File]::WriteAllText($RulesFile, "", $utf8) }
            $before = [System.IO.File]::ReadAllText($RulesFile, $utf8)
            Start-Process notepad.exe $RulesFile -Wait
            $after = [System.IO.File]::ReadAllText($RulesFile, $utf8)
            if ($before -ne $after) {
                Write-Host "Применяю изменения из $RulesFile..."
                $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                    Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
                }
            }
        }
        "apply" {
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            }
        }
        "list" {
            if (Test-Path $RulesFile) {
                $utf8 = [System.Text.UTF8Encoding]::new($false)
                $i = 1
                [System.IO.File]::ReadAllLines($RulesFile, $utf8) | ForEach-Object { Write-Host ("{0,4}  {1}" -f $i, $_); $i++ }
            } else {
                Write-Host "Кастомных правил пока нет ($RulesFile)"
            }
        }
        default {
            Write-Host "Неизвестная подкоманда: vpn rule $SubCmd" -ForegroundColor Red
            Write-Host "Доступно: list, add, rm, edit, apply"
        }
    }
}
