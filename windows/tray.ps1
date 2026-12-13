# mihomo-lite: Windows system tray icon (zero external dependencies, .NET WinForms)
param(
    [string]$MihomoDir = (Join-Path $env:LOCALAPPDATA "mihomo")
)

$ErrorActionPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# Single instance guard
$createdNew = $false
$mutex = New-Object System.Threading.Mutex($true, "Local\mihomo-lite-tray", [ref]$createdNew)
if (-not $createdNew) {
    exit 0
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TrayNative {
    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    public static extern bool DestroyIcon(IntPtr handle);
}
"@

$scriptDir = Split-Path -Parent $PSCommandPath
. (Join-Path $scriptDir "vpn.ps1")
if (-not (Import-VpnModules)) {
    exit 1
}

$MihomoBin = (Get-Command mihomo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue)
if (-not $MihomoBin) {
    $MihomoBin = Join-Path $MihomoDir "mihomo.exe"
}
$CfgPath = Join-Path $MihomoDir "config.yaml"

function New-ShieldIcon {
    param([string]$FillHex, [string]$BorderHex = "#FFFFFF")
    $bmp = New-Object System.Drawing.Bitmap(32, 32)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)

    $pts = [System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF(16, 2)),
        (New-Object System.Drawing.PointF(28, 7)),
        (New-Object System.Drawing.PointF(27, 17)),
        (New-Object System.Drawing.PointF(16, 30)),
        (New-Object System.Drawing.PointF(5, 17)),
        (New-Object System.Drawing.PointF(4, 7))
    )
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddPolygon($pts)

    $brush = New-Object System.Drawing.SolidBrush([System.Drawing.ColorTranslator]::FromHtml($FillHex))
    $pen = New-Object System.Drawing.Pen([System.Drawing.ColorTranslator]::FromHtml($BorderHex), 2.2)
    $g.FillPath($brush, $path)
    $g.DrawPath($pen, $path)

    $brush.Dispose()
    $pen.Dispose()
    $path.Dispose()
    $g.Dispose()

    $hIcon = $bmp.GetHicon()
    $icon = [System.Drawing.Icon]::FromHandle($hIcon).Clone()
    [TrayNative]::DestroyIcon($hIcon) | Out-Null
    $bmp.Dispose()
    return $icon
}

$icons = @{
    active = New-ShieldIcon -FillHex "#22C55E"
    paused = New-ShieldIcon -FillHex "#F59E0B"
    off    = New-ShieldIcon -FillHex "#6B7280"
}

$script:State = @{
    Running = $false
    Mode    = "rule"
    Group   = ""
    Server  = ""
    Nodes   = @()
    Current = ""
    Delays  = @{}
}

$tray = New-Object System.Windows.Forms.NotifyIcon
$tray.Icon = $icons.off
$tray.Text = "mihomo-lite: проверка..."
$tray.Visible = $true

$menu = New-Object System.Windows.Forms.ContextMenuStrip
$tray.ContextMenuStrip = $menu

function Set-TrayTooltip {
    param([string]$Text)
    if ($Text.Length -gt 63) {
        $Text = $Text.Substring(0, 60) + "..."
    }
    $tray.Text = $Text
}

function Show-TrayNotice {
    param([string]$Title, [string]$Body, [string]$TipIcon = "Info")
    $tray.BalloonTipTitle = $Title
    $tray.BalloonTipText = $Body
    $tray.BalloonTipIcon = [System.Windows.Forms.ToolTipIcon]::$TipIcon
    $tray.ShowBalloonTip(2500)
}

$script:AvailableClientUpdate = ""
$script:UpdateCheckInFlight = $false
$script:ManualUpdateCheck = $false
$script:LastUpdateCheckTick = [datetime]::MinValue

function Read-ClientUpdateState {
    $sf = Join-Path $MihomoDir "client-update.state"
    $res = @{ CheckedAt = [int64]0; Latest = ""; Notified = "" }
    if (-not (Test-Path -LiteralPath $sf)) { return $res }
    foreach ($line in (Get-Content -LiteralPath $sf -ErrorAction SilentlyContinue)) {
        if ($line -match '^checked_at=(\d+)$') { $res.CheckedAt = [int64]$matches[1] }
        elseif ($line -match '^latest_version=(.+)$') { $res.Latest = $matches[1].Trim() }
        elseif ($line -match '^notified_version=(.+)$') { $res.Notified = $matches[1].Trim() }
    }
    return $res
}

function Write-ClientUpdateState {
    param([int64]$CheckedAt, [string]$Latest, [string]$Notified)
    $sf = Join-Path $MihomoDir "client-update.state"
    $body = "checked_at=$CheckedAt`nlatest_version=$Latest`nnotified_version=$Notified`n"
    try { [System.IO.File]::WriteAllText($sf, $body, [System.Text.UTF8Encoding]::new($false)) } catch {}
}

function Invoke-ClientUpdateCheck {
    param([switch]$Manual)
    if ($script:UpdateCheckInFlight) { return }
    if (-not $Manual -and -not (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir)) { return }
    $localVer = Get-VpnClientVersion
    $st = Read-ClientUpdateState
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    if (-not $Manual -and ($now - $st.CheckedAt) -lt (12 * 3600)) {
        if ($st.Latest -and (Test-VpnVersionGreater -Remote $st.Latest -Local $localVer)) {
            $script:AvailableClientUpdate = $st.Latest
        } else {
            $script:AvailableClientUpdate = ""
        }
        return
    }
    if (-not $Manual -and ([datetime]::UtcNow - $script:LastUpdateCheckTick).TotalMinutes -lt 30) { return }
    $script:LastUpdateCheckTick = [datetime]::UtcNow
    $script:UpdateCheckInFlight = $true
    $script:ManualUpdateCheck = [bool]$Manual
    try {
        $wc = New-Object System.Net.WebClient
        $wc.Encoding = [System.Text.Encoding]::UTF8
        $wc.add_DownloadStringCompleted({
            param($sender, $ev)
            $isManual = $script:ManualUpdateCheck
            $script:UpdateCheckInFlight = $false
            $script:ManualUpdateCheck = $false
            try { $sender.Dispose() } catch {}
            if ($ev.Cancelled -or $ev.Error -ne $null) {
                if ($isManual) { Show-TrayNotice "mihomo-lite" "Не удалось проверить обновления" "Warning" }
                return
            }
            $remoteVer = ($ev.Result -as [string]).Trim()
            if ($remoteVer -notmatch '^\d+\.\d+(\.\d+)?$') {
                if ($isManual) { Show-TrayNotice "mihomo-lite" "Не удалось проверить обновления" "Warning" }
                return
            }
            $curLocal = Get-VpnClientVersion
            $curState = Read-ClientUpdateState
            $curNow = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
            $hasUpdate = Test-VpnVersionGreater -Remote $remoteVer -Local $curLocal
            $notified = $curState.Notified
            $shouldNotify = $hasUpdate -and ($isManual -or ($notified -ne $remoteVer))
            if ($shouldNotify) { $notified = $remoteVer }
            Write-ClientUpdateState -CheckedAt $curNow -Latest $remoteVer -Notified $notified
            if ($hasUpdate) {
                $script:AvailableClientUpdate = $remoteVer
                if ($shouldNotify) {
                    Show-TrayNotice "mihomo-lite" "Доступно обновление v$remoteVer (текущая v$curLocal)" "Info"
                }
            } else {
                $script:AvailableClientUpdate = ""
                if ($isManual) {
                    Show-TrayNotice "mihomo-lite" "У вас последняя версия (v$curLocal)" "Info"
                }
            }
        })
        $wc.DownloadStringAsync([uri]"https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION")
    } catch {
        $script:UpdateCheckInFlight = $false
        $script:ManualUpdateCheck = $false
        if ($Manual) { Show-TrayNotice "mihomo-lite" "Не удалось проверить обновления" "Warning" }
    }
}

function Update-TrayState {
    param([bool]$FetchProxies = $false)
    $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $proc) {
        $script:State.Running = $false
        $script:State.Mode = "off"
        $script:State.Server = ""
        $script:State.Nodes = @()
        $script:State.Current = ""
        $script:State.Delays = @{}
        $tray.Icon = $icons.off
        Set-TrayTooltip "mihomo-lite: Выключен"
        return
    }

    $script:State.Running = $true
    try {
        $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -TimeoutSec 2
        $mode = if ($cfg.mode) { $cfg.mode.ToString().ToLower() } else { "rule" }
        $script:State.Mode = $mode

        if ($FetchProxies -or -not $script:State.Server) {
            $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies" -TimeoutSec 2).proxies
            $group = Resolve-VpnGroupName -Proxies $proxies
            $script:State.Group = $group
            $info = $proxies.$group
            $script:State.Nodes = if ($info -and $info.all) { @($info.all) } else { @() }
            $script:State.Current = $info.now
            $script:State.Delays = @{}
            foreach ($node in $script:State.Nodes) {
                $hist = $proxies.$node.history
                if ($hist -and $hist[-1].delay -gt 0) {
                    $script:State.Delays[$node] = $hist[-1].delay
                }
            }

            $cur = $group
            $visited = @{}
            $last = $group
            while ($proxies.PSObject.Properties[$cur] -and $proxies.$cur.now -and -not $visited.ContainsKey($cur)) {
                $visited[$cur] = $true
                $last = $proxies.$cur.now
                $cur = $last
            }
            $script:State.Server = $last
        }

        if ($mode -eq "direct") {
            $tray.Icon = $icons.paused
            Set-TrayTooltip "mihomo-lite: Пауза (Direct)"
        } else {
            $tray.Icon = $icons.active
            $srv = if ($script:State.Server) { $script:State.Server } else { $mode }
            Set-TrayTooltip "mihomo-lite: $srv"
        }
    } catch {
        $tray.Icon = $icons.paused
        Set-TrayTooltip "mihomo-lite: API недоступен"
    }
}

function Open-VpnUi {
    $sec = Get-VpnSecret -MihomoDir $MihomoDir
    $uiUrl = if ($sec) { "http://127.0.0.1:9090/ui/#/setup?hostname=127.0.0.1&port=9090&secret=$sec&http=true" } else { "http://127.0.0.1:9090/ui/" }
    Start-Process $uiUrl
}

function Build-TrayMenu {
    Update-TrayState -FetchProxies $true
    $menu.Items.Clear()

    # 1. Status header
    $statusText = if (-not $script:State.Running) {
        "○ VPN: Выключен"
    } elseif ($script:State.Mode -eq "direct") {
        "⏸ VPN: Пауза (Direct)"
    } else {
        $srv = if ($script:State.Server) { $script:State.Server } else { $script:State.Mode }
        "● VPN: $srv"
    }
    $hdr = New-Object System.Windows.Forms.ToolStripMenuItem($statusText)
    $hdr.Enabled = $false
    $menu.Items.Add($hdr) | Out-Null
    $menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator)) | Out-Null

    # 2. Connect / Pause toggle
    if (-not $script:State.Running) {
        $miOn = New-Object System.Windows.Forms.ToolStripMenuItem("▶ Подключиться (vpn on)")
        $miOn.Add_Click({
            Invoke-VpnOn -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath | Out-Null
            Update-TrayState -FetchProxies $true
        })
        $menu.Items.Add($miOn) | Out-Null
    } elseif ($script:State.Mode -eq "direct") {
        $miResume = New-Object System.Windows.Forms.ToolStripMenuItem("▶ Продолжить VPN (Rule)")
        $miResume.Add_Click({
            try {
                Set-VpnMode -MihomoDir $MihomoDir -Mode "rule"
                Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -Method "Patch" -Body '{"mode":"rule"}' -TimeoutSec 2 | Out-Null
                try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -Method "Delete" -TimeoutSec 2 | Out-Null } catch {}
                Update-TrayState -FetchProxies $true
            } catch {
                Show-TrayNotice "mihomo-lite" "Не удалось переключить режим" "Error"
            }
        })
        $menu.Items.Add($miResume) | Out-Null
    } else {
        $miPause = New-Object System.Windows.Forms.ToolStripMenuItem("⏸ Пауза (Direct)")
        $miPause.Add_Click({
            try {
                Set-VpnMode -MihomoDir $MihomoDir -Mode "direct"
                Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -Method "Patch" -Body '{"mode":"direct"}' -TimeoutSec 2 | Out-Null
                try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -Method "Delete" -TimeoutSec 2 | Out-Null } catch {}
                Update-TrayState -FetchProxies $false
            } catch {
                Show-TrayNotice "mihomo-lite" "Не удалось поставить на паузу" "Error"
            }
        })
        $menu.Items.Add($miPause) | Out-Null
    }

    # 3. Server selector submenu
    if ($script:State.Running -and $script:State.Group -and $script:State.Nodes.Count -gt 0) {
        $miSrv = New-Object System.Windows.Forms.ToolStripMenuItem("Сменить сервер ($($script:State.Group))")
        $miPing = New-Object System.Windows.Forms.ToolStripMenuItem("↻ Пинг серверов")
        $miPing.Add_Click({
            try {
                $enc = [uri]::EscapeDataString($script:State.Group)
                Invoke-VpnApi -MihomoDir $MihomoDir -Path "/group/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000" -TimeoutSec 8 | Out-Null
                Show-TrayNotice "mihomo-lite" "Пинг серверов обновлён" "Info"
            } catch {
                Show-TrayNotice "mihomo-lite" "Не удалось проверить пинг" "Warning"
            }
        })
        $miSrv.DropDownItems.Add($miPing) | Out-Null
        $miSrv.DropDownItems.Add((New-Object System.Windows.Forms.ToolStripSeparator)) | Out-Null

        foreach ($node in $script:State.Nodes) {
            $delay = $script:State.Delays[$node]
            $label = if ($delay) { "$node  ($delay ms)" } else { $node }
            $item = New-Object System.Windows.Forms.ToolStripMenuItem($label)
            $item.Tag = $node
            if ($node -eq $script:State.Current) { $item.Checked = $true }
            $item.Add_Click({
                param($sender, $e)
                $chosen = $sender.Tag
                try {
                    $enc = [uri]::EscapeDataString($script:State.Group)
                    $body = (@{ name = $chosen } | ConvertTo-Json -Compress)
                    Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies/$enc" -Method "Put" -Body $body -TimeoutSec 3 | Out-Null
                    try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -Method "Delete" -TimeoutSec 2 | Out-Null } catch {}
                    Update-TrayState -FetchProxies $true
                } catch {
                    Show-TrayNotice "mihomo-lite" "Ошибка переключения сервера" "Error"
                }
            })
            $miSrv.DropDownItems.Add($item) | Out-Null
        }
        $menu.Items.Add($miSrv) | Out-Null
    }

    # 4. Mode submenu
    if ($script:State.Running) {
        $miMode = New-Object System.Windows.Forms.ToolStripMenuItem("Режим ($($script:State.Mode))")
        foreach ($m in @(
            @{ id = "rule";   title = "По правилам (Rule)" },
            @{ id = "global"; title = "Всё через VPN (Global)" },
            @{ id = "direct"; title = "Напрямую (Direct)" }
        )) {
            $mItem = New-Object System.Windows.Forms.ToolStripMenuItem($m.title)
            $mItem.Tag = $m.id
            if ($script:State.Mode -eq $m.id) { $mItem.Checked = $true }
            $mItem.Add_Click({
                param($sender, $e)
                $modeId = $sender.Tag
                try {
                    Set-VpnMode -MihomoDir $MihomoDir -Mode $modeId
                    $body = (@{ mode = $modeId } | ConvertTo-Json -Compress)
                    Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -Method "Patch" -Body $body -TimeoutSec 2 | Out-Null
                    try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -Method "Delete" -TimeoutSec 2 | Out-Null } catch {}
                    Update-TrayState -FetchProxies $true
                } catch {
                    Show-TrayNotice "mihomo-lite" "Не удалось сменить режим" "Error"
                }
            })
            $miMode.DropDownItems.Add($mItem) | Out-Null
        }
        $menu.Items.Add($miMode) | Out-Null
    }

    $menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator)) | Out-Null

    # 5. Web UI & Update
    $miUi = New-Object System.Windows.Forms.ToolStripMenuItem("Открыть Web UI")
    $miUi.Add_Click({ Open-VpnUi })
    $menu.Items.Add($miUi) | Out-Null

    $miUpd = New-Object System.Windows.Forms.ToolStripMenuItem("Обновить подписку")
    $miUpd.Add_Click({
        $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
        if ($ok) {
            Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            Update-TrayState -FetchProxies $true
            Show-TrayNotice "mihomo-lite" "Подписка обновлена" "Info"
        } else {
            Show-TrayNotice "mihomo-lite" "Ошибка обновления подписки" "Error"
        }
    })
    $menu.Items.Add($miUpd) | Out-Null

    if ($script:AvailableClientUpdate -and (Test-VpnVersionGreater -Remote $script:AvailableClientUpdate -Local (Get-VpnClientVersion))) {
        $miUpgrade = New-Object System.Windows.Forms.ToolStripMenuItem("⬆ Обновить клиент (v$($script:AvailableClientUpdate))")
        $miUpgrade.Add_Click({
            $ok = Invoke-VpnUpgradeClient -MihomoDir $MihomoDir -FromTray
            if ($ok) {
                $script:AvailableClientUpdate = ""
                Show-TrayNotice "mihomo-lite" "Клиент mihomo-lite обновлён, перезапускаю трей..." "Info"
                $timer.Stop()
                $tray.Visible = $false
                try { $mutex.ReleaseMutex() } catch {}
                try { $mutex.Dispose() } catch {}
                Start-Process -FilePath "powershell.exe" -ArgumentList "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$PSCommandPath`" -MihomoDir `"$MihomoDir`"" -WindowStyle Hidden
                [System.Windows.Forms.Application]::Exit()
            } else {
                Show-TrayNotice "mihomo-lite" "Ошибка обновления клиента (выполните: vpn upgrade)" "Error"
            }
        })
        $menu.Items.Add($miUpgrade) | Out-Null
    } else {
        $miCheckUpd = New-Object System.Windows.Forms.ToolStripMenuItem("Проверить обновления")
        $miCheckUpd.Add_Click({ Invoke-ClientUpdateCheck -Manual })
        $menu.Items.Add($miCheckUpd) | Out-Null
    }

    $miAutoCheck = New-Object System.Windows.Forms.ToolStripMenuItem("Автопроверка обновлений")
    $miAutoCheck.Checked = Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir
    $miAutoCheck.Add_Click({
        $offFile = Join-Path $MihomoDir "update-check.off"
        if (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir) {
            try {
                if (-not (Test-Path -LiteralPath $MihomoDir)) { New-Item -ItemType Directory -Path $MihomoDir -Force | Out-Null }
                [System.IO.File]::WriteAllText($offFile, "", [System.Text.UTF8Encoding]::new($false))
                Show-TrayNotice "mihomo-lite" "Автопроверка обновлений выключена" "Info"
            } catch {}
        } else {
            Remove-Item -LiteralPath $offFile -Force -ErrorAction SilentlyContinue
            Show-TrayNotice "mihomo-lite" "Автопроверка обновлений включена" "Info"
        }
    })
    $menu.Items.Add($miAutoCheck) | Out-Null

    $menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator)) | Out-Null

    # 6. VPN Off & Close Tray
    if ($script:State.Running) {
        $miOff = New-Object System.Windows.Forms.ToolStripMenuItem("Выключить VPN (vpn off)")
        $miOff.Add_Click({
            Invoke-VpnOff | Out-Null
            Update-TrayState -FetchProxies $false
        })
        $menu.Items.Add($miOff) | Out-Null
    }

    $miExit = New-Object System.Windows.Forms.ToolStripMenuItem("Закрыть иконку")
    $miExit.Add_Click({
        $timer.Stop()
        $tray.Visible = $false
        $tray.Dispose()
        foreach ($ic in $icons.Values) { $ic.Dispose() }
        [System.Windows.Forms.Application]::Exit()
    })
    $menu.Items.Add($miExit) | Out-Null
}

$menu.Add_Opening({ Build-TrayMenu })
$tray.Add_DoubleClick({ Open-VpnUi })

$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 5000
$timer.Add_Tick({
    Update-TrayState -FetchProxies $false
    Invoke-ClientUpdateCheck
})
$timer.Start()

Update-TrayState -FetchProxies $true
Invoke-ClientUpdateCheck

try {
    [System.Windows.Forms.Application]::Run()
} finally {
    $timer.Stop()
    $tray.Visible = $false
    $tray.Dispose()
    foreach ($ic in $icons.Values) { $ic.Dispose() }
    try { $mutex.ReleaseMutex() } catch {}
    try { $mutex.Dispose() } catch {}
}
