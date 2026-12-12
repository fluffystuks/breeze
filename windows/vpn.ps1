# Lightweight mihomo VPN (TUN mode) for Windows PowerShell
function vpn {
    param(
        [Parameter(Position = 0)][string]$Action = "status",
        [Parameter(Position = 1)][string]$Arg = ""
    )

    $MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
    $MihomoBin = (Get-Command mihomo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue)
    if (-not $MihomoBin) {
        $MihomoBin = Join-Path $MihomoDir "mihomo.exe"
    }
    $UpdatePy = Join-Path $MihomoDir "update.py"
    $CfgPath = Join-Path $MihomoDir "config.yaml"

    switch ($Action.ToLower()) {
        "on" {
            if (-not (Test-Path $MihomoBin)) {
                Write-Host "mihomo.exe не найден в $MihomoBin" -ForegroundColor Red
                return
            }
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                Write-Host "mihomo уже запущен"
                return
            }
            # TUN на Windows требует запуска от имени администратора
            Start-Process -FilePath $MihomoBin -ArgumentList "-d `"$MihomoDir`"" -Verb RunAs -WindowStyle Hidden
            Write-Host "VPN ON (mihomo TUN)"
        }
        "off" {
            try {
                Get-Process -Name mihomo -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction Stop
            } catch {
                Start-Process -FilePath "taskkill" -ArgumentList "/F /IM mihomo.exe" -Verb RunAs -WindowStyle Hidden -Wait
            }
            Write-Host "VPN OFF"
        }
        "add" {
            if (-not $Arg) {
                Write-Host "Использование: vpn add <ссылка_на_подписку>"
                return
            }
            $py = (Get-Command python, python3, py -ErrorAction SilentlyContinue | Select-Object -First 1).Source
            if (-not $py) { Write-Host "Python не найден в PATH" -ForegroundColor Red; return }
            & $py $UpdatePy add $Arg
            if ($LASTEXITCODE -eq 0 -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
                Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" | Out-Null
                Write-Host "mihomo перезагружен с новым конфигом"
            }
        }
        "update" {
            $py = (Get-Command python, python3, py -ErrorAction SilentlyContinue | Select-Object -First 1).Source
            if (-not $py) { Write-Host "Python не найден в PATH" -ForegroundColor Red; return }
            & $py $UpdatePy
            if ($LASTEXITCODE -eq 0 -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
                Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" | Out-Null
                Write-Host "mihomo перезагружен с новым конфигом"
            }
        }
        "ui" {
            Start-Process "http://127.0.0.1:9090/ui"
        }
        default {
            $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
            if (-not $proc) {
                Write-Host "mihomo: stopped"
                return
            }
            $ramMb = [math]::Round($proc.WorkingSet64 / 1MB, 1)
            Write-Host ("PID {0} | RAM {1} MB" -f $proc.Id, $ramMb)
            try {
                $cfg = Invoke-RestMethod "http://127.0.0.1:9090/configs"
                $rules = (Invoke-RestMethod "http://127.0.0.1:9090/rules").rules
                $proxies = (Invoke-RestMethod "http://127.0.0.1:9090/proxies").proxies
                Write-Host ("Режим: {0} | Правил: {1}" -f $cfg.mode, $rules.Count)

                $mainGroup = if ($proxies.PSObject.Properties["Зарубежные сайты"]) { "Зарубежные сайты" } else { "GLOBAL" }
                if ($mainGroup -eq "GLOBAL") {
                    foreach ($p in $proxies.PSObject.Properties) {
                        if ($p.Value.type -eq "Selector" -and $p.Name -ne "GLOBAL" -and $p.Value.now) {
                            $mainGroup = $p.Name
                            break
                        }
                    }
                }

                $cur = $mainGroup
                $chain = @()
                $visited = @{}
                while ($proxies.PSObject.Properties[$cur] -and $proxies.$cur.now -and -not $visited.ContainsKey($cur)) {
                    $visited[$cur] = $true
                    $nxt = $proxies.$cur.now
                    $chain += $nxt
                    $cur = $nxt
                }
                $server = if ($chain.Count -gt 0) { $chain[-1] } else { $mainGroup }
                $ping = "—"
                try {
                    $enc = [uri]::EscapeDataString($server)
                    $d = Invoke-RestMethod "http://127.0.0.1:9090/proxies/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000"
                    $ping = "$($d.delay) ms"
                } catch {}
                Write-Host ("Сервер ({0}): {1}" -f $mainGroup, ($chain -join " -> "))
                Write-Host ("Пинг: {0}" -f $ping)
            } catch {
                Write-Host "API недоступен (http://127.0.0.1:9090)"
            }
        }
    }
}
