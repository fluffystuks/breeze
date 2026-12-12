# mihomo-lite: API auth, reload, ping, node selection, live trace

function Get-VpnSecret {
    param([string]$MihomoDir)
    $sf = Join-Path $MihomoDir "api.secret"
    if (Test-Path $sf) {
        $v = (Get-Content -Path $sf -Raw).Trim()
        if ($v) { return $v }
    }
    $cfg = Join-Path $MihomoDir "config.yaml"
    if (Test-Path $cfg) {
        $m = [regex]::Match([System.IO.File]::ReadAllText($cfg), '(?m)^secret:\s*"([^"]+)"')
        if ($m.Success) { return $m.Groups[1].Value }
    }
    return ""
}

function Ensure-VpnSecret {
    param([string]$MihomoDir)
    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
    $sf = Join-Path $MihomoDir "api.secret"
    if (Test-Path $sf) {
        $v = (Get-Content -Path $sf -Raw).Trim()
        if ($v) { return $v }
    }
    $tok = Get-VpnSecret -MihomoDir $MihomoDir
    if (-not $tok) {
        $bytes = New-Object byte[] 16
        $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
        try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
        $tok = ($bytes | ForEach-Object { $_.ToString("x2") }) -join ""
    }
    [System.IO.File]::WriteAllText($sf, $tok + "`n", [System.Text.UTF8Encoding]::new($false))
    return $tok
}

function Invoke-VpnApi {
    param(
        [string]$MihomoDir,
        [string]$Path,
        [string]$Method = "Get",
        [string]$Body = "",
        [int]$TimeoutSec = 4
    )
    $sec = Get-VpnSecret -MihomoDir $MihomoDir
    $req = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:9090$Path")
    $req.Method = $Method.ToUpper()
    $req.Timeout = $TimeoutSec * 1000
    $req.ReadWriteTimeout = $TimeoutSec * 1000
    $req.Proxy = $null
    if ($sec) {
        $req.Headers.Add("Authorization", "Bearer $sec")
    }
    if ($Body) {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Body)
        $req.ContentType = "application/json; charset=utf-8"
        $req.ContentLength = $bytes.Length
        $reqStream = $req.GetRequestStream()
        $reqStream.Write($bytes, 0, $bytes.Length)
        $reqStream.Close()
    }
    $resp = $req.GetResponse()
    try {
        $reader = New-Object System.IO.StreamReader($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)
        $raw = $reader.ReadToEnd()
        $reader.Close()
    } finally {
        $resp.Close()
    }
    if (-not $raw -or -not $raw.Trim()) { return $null }
    return ($raw | ConvertFrom-Json)
}

function Invoke-MihomoReload {
    param([string]$MihomoDir, [string]$CfgPath)
    $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $proc) {
        return $false
    }
    $ramMb = $proc.WorkingSet64 / 1MB

    # Full in-process /restart only when RAM > 180 MB; otherwise seamless hot-reload
    if ($ramMb -gt 180) {
        $restarted = $false
        try {
            Invoke-VpnApi -MihomoDir $MihomoDir -Path "/restart" -Method "Post" -TimeoutSec 5 | Out-Null
            $restarted = $true
        } catch {
            try {
                Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:9090/restart" -TimeoutSec 5 | Out-Null
                $restarted = $true
            } catch {}
        }
        if ($restarted) {
            Start-Sleep -Milliseconds 500
            for ($i = 0; $i -lt 6; $i++) {
                try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/version" -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 400 }
            }
            Write-Host "mihomo перезагружен (память очищена)" -ForegroundColor Green
            return $true
        }
    }

    $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
    try {
        Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs?force=true" -Method "Put" -Body $body -TimeoutSec 5 | Out-Null
        Write-Host "mihomo обновлён без разрыва соединений" -ForegroundColor Green
        return $true
    } catch {
        try {
            Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" -TimeoutSec 5 | Out-Null
            Write-Host "mihomo обновлён без разрыва соединений" -ForegroundColor Green
            return $true
        } catch {
            Write-Host "Внимание: mihomo запущен, но API (http://127.0.0.1:9090) не ответил. Выполните: vpn restart" -ForegroundColor Yellow
            return $false
        }
    }
}

function Invoke-VpnPing {
    param([string]$MihomoDir, [string]$Arg = "")
    try {
        $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies" -TimeoutSec 4).proxies
        $group = Resolve-VpnGroupName -Proxies $proxies -Requested $Arg
        $info = $proxies.$group
        $now = $info.now
        $nodes = @($info.all)
        Write-Host "Пингую группу «$group» ($($nodes.Count) серверов)..."
        $enc = [uri]::EscapeDataString($group)
        $delays = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/group/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000" -TimeoutSec 10
        $rows = @()
        for ($i = 0; $i -lt $nodes.Count; $i++) {
            $n = $nodes[$i]
            $d = if ($delays.PSObject.Properties[$n]) { [int]$delays.$n } else { 0 }
            $rows += [pscustomobject]@{ Sort = $(if ($d -gt 0) { $d } else { 99999 }); Idx = ($i + 1); Name = $n; Delay = $d }
        }
        $rows | Sort-Object Sort, Idx | ForEach-Object {
            $mark = if ($_.Name -eq $now) { "*" } else { " " }
            $dStr = if ($_.Delay -gt 0) { "{0,4} ms" -f $_.Delay } else { "timeout" }
            Write-Host ("{0} {1,2}. {2}  {3}" -f $mark, $_.Idx, $dStr, $_.Name)
        }
    } catch {
        Write-Host "Ошибка пинга / API недоступен (http://127.0.0.1:9090)" -ForegroundColor Red
    }
}

function Invoke-VpnUse {
    param([string]$MihomoDir, [string]$Arg = "", [string[]]$Rest = @())
    try {
        $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies" -TimeoutSec 4).proxies
        $groupReq = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
        $group = Resolve-VpnGroupName -Proxies $proxies -Requested $groupReq
        $info = $proxies.$group
        $nodes = @($info.all)
        $now = $info.now
        $pick = $Arg

        if (-not $pick) {
            Write-Host "Группа: $group"
            for ($i = 0; $i -lt $nodes.Count; $i++) {
                $n = $nodes[$i]
                $mark = if ($n -eq $now) { "*" } else { " " }
                $hist = if ($proxies.PSObject.Properties[$n] -and $proxies.$n.history) { $proxies.$n.history } else { @() }
                $dStr = if ($hist.Count -gt 0 -and $hist[-1].delay) { "{0,4} ms" -f $hist[-1].delay } else { "      —" }
                Write-Host ("{0} {1,2}. {2}  {3}" -f $mark, ($i + 1), $dStr, $n)
            }
            $pick = (Read-Host "Выберите номер или имя (Enter — отмена)").Trim()
            if (-not $pick) { return }
        }

        $chosen = $null
        if ($pick -match "^\d+$") {
            $idx = [int]$pick
            if ($idx -ge 1 -and $idx -le $nodes.Count) { $chosen = $nodes[$idx - 1] }
        } else {
            $chosen = $nodes | Where-Object { $_ -like "*$pick*" } | Select-Object -First 1
        }

        if (-not $chosen) {
            Write-Host "Сервер не найден: $pick" -ForegroundColor Red
            return
        }
        $enc = [uri]::EscapeDataString($group)
        $body = (@{ name = $chosen } | ConvertTo-Json -Compress)
        Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies/$enc" -Method "Put" -Body $body -TimeoutSec 4 | Out-Null
        Write-Host "Сервер ($group) переключён на: $chosen" -ForegroundColor Green
    } catch {
        Write-Host "Ошибка переключения / API недоступен (http://127.0.0.1:9090)" -ForegroundColor Red
    }
}

function Invoke-VpnTrace {
    param([string]$MihomoDir, [string]$Arg = "")
    $limit = if ($Arg -match "^\d+$") { [int]$Arg } else { 20 }
    try {
        $conns = @((Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -TimeoutSec 4).connections)
        if ($conns.Count -eq 0) {
            Write-Host "Активных соединений сейчас нет."
            return
        }
        Write-Host ("{0,-36} {1,-28} {2}" -f "ХОСТ", "ПРАВИЛО", "МАРШРУТ")
        Write-Host ("-" * 92)
        $conns | Select-Object -Last $limit | ForEach-Object {
            $m = $_.metadata
            $h = if ($m.host) { $m.host } elseif ($m.sniffHost) { $m.sniffHost } else { $m.destinationIP }
            $hp = if ($m.destinationPort) { "${h}:$($m.destinationPort)" } else { "$h" }
            $rStr = if ($_.rulePayload) { "$($_.rule)($($_.rulePayload))" } else { "$($_.rule)" }
            $chain = ($_.chains -join " <- ")
            if ($hp.Length -gt 35) { $hp = $hp.Substring(0, 35) }
            if ($rStr.Length -gt 27) { $rStr = $rStr.Substring(0, 27) }
            Write-Host ("{0,-36} {1,-28} {2}" -f $hp, $rStr, $chain)
        }
    } catch {
        Write-Host "API 127.0.0.1:9090 недоступен" -ForegroundColor Red
    }
}
