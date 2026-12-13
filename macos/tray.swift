import Cocoa
import Foundation

// MARK: - CLI Args & Single-Instance Lock

struct AppConfig {
    let cfgDir: String
    let scriptPath: String

    static func parse() -> AppConfig {
        let args = CommandLine.arguments
        var cfgDir = FileManager.default.fileExists(atPath: "/opt/homebrew")
            ? "/opt/homebrew/etc/mihomo"
            : "/usr/local/etc/mihomo"
        var scriptPath = NSHomeDirectory() + "/Developments/mihomo-lite/vpn.zsh"

        var i = 1
        while i < args.count {
            if args[i] == "--cfg-dir", i + 1 < args.count {
                cfgDir = args[i + 1]
                i += 2
            } else if args[i] == "--script", i + 1 < args.count {
                scriptPath = args[i + 1]
                i += 2
            } else {
                i += 1
            }
        }
        return AppConfig(cfgDir: cfgDir, scriptPath: scriptPath)
    }
}

private var lockFD: Int32 = -1
func acquireSingleInstanceLock() -> Bool {
    let lockPath = "/tmp/mihomo-lite-tray.lock"
    lockFD = open(lockPath, O_CREAT | O_RDWR, 0o600)
    if lockFD < 0 { return true }
    if flock(lockFD, LOCK_EX | LOCK_NB) != 0 {
        close(lockFD)
        return false
    }
    return true
}

// MARK: - API & State

struct TrayState {
    var running: Bool = false
    var mode: String = "off"
    var group: String = ""
    var currentNode: String = ""
    var resolvedServer: String = ""
    var nodes: [String] = []
    var delays: [String: Int] = [:]
}

final class MihomoClient {
    let cfgDir: String
    let baseURL = "http://127.0.0.1:9090"
    let session: URLSession

    init(cfgDir: String) {
        self.cfgDir = cfgDir
        let cfg = URLSessionConfiguration.ephemeral
        cfg.urlCache = nil
        cfg.httpCookieStorage = nil
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        self.session = URLSession(configuration: cfg)
    }

    func readSecret() -> String {
        let sf = (cfgDir as NSString).appendingPathComponent("api.secret")
        if let s = try? String(contentsOfFile: sf, encoding: .utf8) {
            let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { return trimmed }
        }
        let cf = (cfgDir as NSString).appendingPathComponent("config.yaml")
        if let content = try? String(contentsOfFile: cf, encoding: .utf8) {
            for line in content.components(separatedBy: .newlines) {
                if line.hasPrefix("secret:") {
                    let parts = line.components(separatedBy: "\"")
                    if parts.count >= 2 { return parts[1] }
                }
            }
        }
        return ""
    }

    func saveMode(_ mode: String) {
        let mf = (cfgDir as NSString).appendingPathComponent("mode.txt")
        try? (mode + "\n").write(toFile: mf, atomically: true, encoding: .utf8)
    }

    func isProcessRunning() -> Bool {
        // Read process names in-process on each tick. Keep pgrep as a fallback
        // if access is restricted or the process list outgrows the buffer.
        var mib = [CTL_KERN, KERN_PROC, KERN_PROC_ALL]
        var size = 0
        if sysctl(&mib, 3, nil, &size, nil, 0) == 0 {
            let stride = MemoryLayout<kinfo_proc>.stride
            var processes = [kinfo_proc](repeating: kinfo_proc(), count: size / stride + 32)
            size = processes.count * stride
            if sysctl(&mib, 3, &processes, &size, nil, 0) == 0 {
                return processes.prefix(size / stride).contains { process in
                    var command = process.kp_proc.p_comm
                    return withUnsafeBytes(of: &command) { strcmp($0.baseAddress!, "mihomo") == 0 }
                }
            }
        }

        let task = Process()
        task.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
        task.arguments = ["-x", "mihomo"]
        task.standardOutput = Pipe()
        task.standardError = Pipe()
        do {
            try task.run()
            task.waitUntilExit()
            return task.terminationStatus == 0
        } catch {
            return false
        }
    }

    func requestJSON(path: String, method: String = "GET", body: [String: Any]? = nil, timeout: TimeInterval = 2.0) -> [String: Any]? {
        guard let url = URL(string: baseURL + path) else { return nil }
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = method
        let sec = readSecret()
        if !sec.isEmpty {
            req.setValue("Bearer \(sec)", forHTTPHeaderField: "Authorization")
        }
        if let body = body, let data = try? JSONSerialization.data(withJSONObject: body) {
            req.httpBody = data
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }

        let sem = DispatchSemaphore(value: 0)
        var result: [String: Any]? = nil
        let task = session.dataTask(with: req) { data, response, _ in
            defer { sem.signal() }
            if let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) {
                if let data = data, !data.isEmpty,
                   let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                    result = obj
                } else {
                    result = [:]
                }
            }
        }
        task.resume()
        _ = sem.wait(timeout: .now() + timeout + 0.3)
        return result
    }

    func fetchState(includeProxies: Bool = true, previous: TrayState? = nil) -> TrayState {
        var st = TrayState()
        guard isProcessRunning() else {
            return st
        }
        st.running = true

        guard let cfg = requestJSON(path: "/configs", timeout: 1.8) else {
            st.mode = "api_error"
            return st
        }
        st.mode = (cfg["mode"] as? String ?? "rule").lowercased()

        if !includeProxies, let prev = previous, !prev.resolvedServer.isEmpty {
            st.group = prev.group
            st.currentNode = prev.currentNode
            st.resolvedServer = prev.resolvedServer
            return st
        }

        if let proxiesResp = requestJSON(path: "/proxies", timeout: 2.0),
           let proxies = proxiesResp["proxies"] as? [String: [String: Any]] {
            var group = ""
            if proxies["Зарубежные сайты"] != nil {
                group = "Зарубежные сайты"
            } else if proxies["PROXY"] != nil {
                group = "PROXY"
            } else {
                for (name, info) in proxies {
                    if (info["type"] as? String) == "Selector", name != "GLOBAL", info["all"] != nil {
                        group = name
                        break
                    }
                }
                if group.isEmpty { group = "GLOBAL" }
            }

            st.group = group
            if let gInfo = proxies[group] {
                st.currentNode = gInfo["now"] as? String ?? ""
                st.nodes = gInfo["all"] as? [String] ?? []
            }

            // Follow chain to actual exit server
            var cur = group
            var visited = Set<String>()
            var last = group
            while let info = proxies[cur], let nxt = info["now"] as? String, !visited.contains(cur) {
                visited.insert(cur)
                last = nxt
                cur = nxt
            }
            st.resolvedServer = last

            // Collect cached delays
            for node in st.nodes {
                if let nInfo = proxies[node],
                   let hist = nInfo["history"] as? [[String: Any]],
                   let lastEntry = hist.last,
                   let d = lastEntry["delay"] as? Int, d > 0 {
                    st.delays[node] = d
                }
            }
        }
        return st
    }
}

// MARK: - Shield Icon Drawing

func makeShieldIcon(fill: NSColor) -> NSImage {
    let size = NSSize(width: 18, height: 18)
    let img = NSImage(size: size, flipped: false) { _ in
        let path = NSBezierPath()
        path.move(to: NSPoint(x: 9.0, y: 16.5))
        path.line(to: NSPoint(x: 15.5, y: 13.8))
        path.line(to: NSPoint(x: 15.0, y: 8.0))
        path.line(to: NSPoint(x: 9.0, y: 1.5))
        path.line(to: NSPoint(x: 3.0, y: 8.0))
        path.line(to: NSPoint(x: 2.5, y: 13.8))
        path.close()

        fill.setFill()
        path.fill()

        NSColor.white.withAlphaComponent(0.9).setStroke()
        path.lineWidth = 1.25
        path.stroke()
        return true
    }
    img.isTemplate = false
    return img
}

// MARK: - App Delegate

final class TrayAppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    let config: AppConfig
    let client: MihomoClient
    var statusItem: NSStatusItem!
    var menu: NSMenu!
    var state = TrayState()
    var timer: Timer?
    var updateCheckTimer: Timer?
    var availableClientUpdate: String? = nil

    let iconActive = makeShieldIcon(fill: NSColor(red: 0.13, green: 0.77, blue: 0.37, alpha: 1.0))
    let iconPaused = makeShieldIcon(fill: NSColor(red: 0.96, green: 0.62, blue: 0.04, alpha: 1.0))
    let iconOff    = makeShieldIcon(fill: NSColor(red: 0.56, green: 0.56, blue: 0.58, alpha: 1.0))

    init(config: AppConfig) {
        self.config = config
        self.client = MihomoClient(cfgDir: config.cfgDir)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        menu = NSMenu()
        menu.delegate = self
        statusItem.menu = menu

        refreshAsync(includeProxies: true)
        timer = Timer.scheduledTimer(withTimeInterval: 5.0, repeats: true) { [weak self] _ in
            self?.refreshAsync(includeProxies: false)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 5.0) { [weak self] in
            self?.checkClientUpdateAsync()
        }
        updateCheckTimer = Timer.scheduledTimer(withTimeInterval: 3600.0, repeats: true) { [weak self] _ in
            self?.checkClientUpdateAsync()
        }
    }

    func refreshAsync(includeProxies: Bool = true, completion: (() -> Void)? = nil) {
        let prev = state
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self = self else { return }
            let newState = self.client.fetchState(includeProxies: includeProxies, previous: prev)
            DispatchQueue.main.async {
                let iconChanged = self.statusItem.button?.image == nil ||
                    self.state.mode != newState.mode || self.state.running != newState.running ||
                    self.state.resolvedServer != newState.resolvedServer
                self.state = newState
                if iconChanged { self.updateIcon() }
                completion?()
            }
        }
    }

    func updateIcon() {
        guard let btn = statusItem.button else { return }
        if !state.running {
            btn.image = iconOff
            btn.toolTip = "mihomo-lite: Выключен"
        } else if state.mode == "direct" {
            btn.image = iconPaused
            btn.toolTip = "mihomo-lite: Пауза (Direct)"
        } else if state.mode == "api_error" {
            btn.image = iconPaused
            btn.toolTip = "mihomo-lite: API недоступен"
        } else {
            btn.image = iconActive
            let srv = state.resolvedServer.isEmpty ? state.mode : state.resolvedServer
            btn.toolTip = "mihomo-lite: \(srv)"
        }
    }

    func menuWillOpen(_ menu: NSMenu) {
        // Refresh synchronously with short timeout so menu is always up to date
        state = client.fetchState()
        updateIcon()
        rebuildMenu()
    }

    func rebuildMenu() {
        menu.removeAllItems()

        // 1. Status header
        let statusTitle: String
        if !state.running {
            statusTitle = "○ VPN: Выключен"
        } else if state.mode == "direct" {
            statusTitle = "⏸ VPN: Пауза (Direct)"
        } else if state.mode == "api_error" {
            statusTitle = "⚠ VPN: API недоступен"
        } else {
            let srv = state.resolvedServer.isEmpty ? state.mode : state.resolvedServer
            statusTitle = "● VPN: \(srv)"
        }
        let header = NSMenuItem(title: statusTitle, action: nil, keyEquivalent: "")
        header.isEnabled = false
        menu.addItem(header)
        menu.addItem(NSMenuItem.separator())

        // 2. Connect / Pause
        if !state.running {
            let onItem = NSMenuItem(title: "▶ Подключиться (vpn on)", action: #selector(handleVpnOn), keyEquivalent: "")
            onItem.target = self
            menu.addItem(onItem)
        } else if state.mode == "direct" {
            let resumeItem = NSMenuItem(title: "▶ Продолжить VPN (Rule)", action: #selector(handleResume), keyEquivalent: "")
            resumeItem.target = self
            menu.addItem(resumeItem)
        } else {
            let pauseItem = NSMenuItem(title: "⏸ Пауза (Direct)", action: #selector(handlePause), keyEquivalent: "")
            pauseItem.target = self
            menu.addItem(pauseItem)
        }

        // 3. Server submenu
        if state.running && !state.group.isEmpty && !state.nodes.isEmpty {
            let srvParent = NSMenuItem(title: "Сменить сервер (\(state.group))", action: nil, keyEquivalent: "")
            let sub = NSMenu()

            let pingItem = NSMenuItem(title: "↻ Пинг серверов", action: #selector(handlePingGroup), keyEquivalent: "")
            pingItem.target = self
            sub.addItem(pingItem)
            sub.addItem(NSMenuItem.separator())

            for node in state.nodes {
                var title = node
                if let d = state.delays[node] {
                    title = "\(node)  (\(d) ms)"
                }
                let item = NSMenuItem(title: title, action: #selector(handleSelectNode(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = node
                if node == state.currentNode {
                    item.state = .on
                }
                sub.addItem(item)
            }
            srvParent.submenu = sub
            menu.addItem(srvParent)
        }

        // 4. Mode submenu
        if state.running && state.mode != "api_error" {
            let modeParent = NSMenuItem(title: "Режим (\(state.mode))", action: nil, keyEquivalent: "")
            let sub = NSMenu()
            let modes: [(String, String)] = [
                ("rule", "По правилам (Rule)"),
                ("global", "Всё через VPN (Global)"),
                ("direct", "Напрямую (Direct)")
            ]
            for (id, label) in modes {
                let item = NSMenuItem(title: label, action: #selector(handleSelectMode(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = id
                if state.mode == id { item.state = .on }
                sub.addItem(item)
            }
            modeParent.submenu = sub
            menu.addItem(modeParent)
        }

        menu.addItem(NSMenuItem.separator())

        // 5. Web UI & Update
        let uiItem = NSMenuItem(title: "Открыть Web UI", action: #selector(handleOpenUI), keyEquivalent: "")
        uiItem.target = self
        menu.addItem(uiItem)

        let updItem = NSMenuItem(title: "Обновить подписку", action: #selector(handleUpdateSub), keyEquivalent: "")
        updItem.target = self
        menu.addItem(updItem)

        if let newVer = availableClientUpdate, isVersionGreater(newVer, than: readLocalVersion()) {
            let upgradeItem = NSMenuItem(title: "⬆ Обновить клиент (v\(newVer))", action: #selector(handleUpgradeClient), keyEquivalent: "")
            upgradeItem.target = self
            menu.addItem(upgradeItem)
        } else {
            let checkItem = NSMenuItem(title: "Проверить обновления", action: #selector(handleCheckUpdates), keyEquivalent: "")
            checkItem.target = self
            menu.addItem(checkItem)
        }

        let autoCheckItem = NSMenuItem(title: "Автопроверка обновлений", action: #selector(handleToggleUpdateCheck), keyEquivalent: "")
        autoCheckItem.target = self
        autoCheckItem.state = isUpdateCheckEnabled() ? .on : .off
        menu.addItem(autoCheckItem)

        menu.addItem(NSMenuItem.separator())

        // 6. VPN Off & Exit Tray
        if state.running {
            let offItem = NSMenuItem(title: "Выключить VPN (vpn off)", action: #selector(handleVpnOff), keyEquivalent: "")
            offItem.target = self
            menu.addItem(offItem)
        }

        let quitItem = NSMenuItem(title: "Закрыть иконку", action: #selector(handleQuit), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)
    }

    // MARK: - Actions

    func notify(_ text: String) {
        let escaped = text
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
        let task = Process()
        task.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        task.arguments = ["-e", "display notification \"\(escaped)\" with title \"mihomo-lite\""]
        try? task.run()
    }

    func runAdminShell(_ cmd: String, completion: @escaping (Bool) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            let escaped = cmd.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            task.arguments = ["-e", "do shell script \"\(escaped)\" with administrator privileges"]
            task.standardOutput = Pipe()
            task.standardError = Pipe()
            var ok = false
            do {
                try task.run()
                task.waitUntilExit()
                ok = (task.terminationStatus == 0)
            } catch {
                ok = false
            }
            DispatchQueue.main.async {
                completion(ok)
            }
        }
    }

    func readLocalVersion() -> String {
        let repoDir = (config.scriptPath as NSString).deletingLastPathComponent
        let vf = (repoDir as NSString).appendingPathComponent("VERSION")
        if let v = try? String(contentsOfFile: vf, encoding: .utf8) {
            let trimmed = v.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { return trimmed }
        }
        return "0.0.0"
    }

    func parseVersion(_ v: String) -> [Int]? {
        let clean = v.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "^v", with: "", options: .regularExpression)
        let parts = clean.split(separator: ".")
        guard parts.count >= 2 && parts.count <= 3 else { return nil }
        var nums: [Int] = []
        for p in parts {
            guard let n = Int(p) else { return nil }
            nums.append(n)
        }
        while nums.count < 3 { nums.append(0) }
        return nums
    }

    func isVersionGreater(_ remote: String, than local: String) -> Bool {
        guard let r = parseVersion(remote), let l = parseVersion(local) else { return false }
        for i in 0..<3 {
            if r[i] != l[i] { return r[i] > l[i] }
        }
        return false
    }

    func readUpdateState() -> (checkedAt: Int, latest: String, notified: String) {
        let sf = (config.cfgDir as NSString).appendingPathComponent("client-update.state")
        guard let content = try? String(contentsOfFile: sf, encoding: .utf8) else {
            return (0, "", "")
        }
        var checkedAt = 0
        var latest = ""
        var notified = ""
        for line in content.components(separatedBy: .newlines) {
            if line.hasPrefix("checked_at=") {
                checkedAt = Int(line.dropFirst("checked_at=".count).trimmingCharacters(in: .whitespaces)) ?? 0
            } else if line.hasPrefix("latest_version=") {
                latest = String(line.dropFirst("latest_version=".count)).trimmingCharacters(in: .whitespaces)
            } else if line.hasPrefix("notified_version=") {
                notified = String(line.dropFirst("notified_version=".count)).trimmingCharacters(in: .whitespaces)
            }
        }
        return (checkedAt, latest, notified)
    }

    func writeUpdateState(checkedAt: Int, latest: String, notified: String) {
        let sf = (config.cfgDir as NSString).appendingPathComponent("client-update.state")
        let body = "checked_at=\(checkedAt)\nlatest_version=\(latest)\nnotified_version=\(notified)\n"
        try? body.write(toFile: sf, atomically: true, encoding: .utf8)
    }

    func isUpdateCheckEnabled() -> Bool {
        let offFile = (config.cfgDir as NSString).appendingPathComponent("update-check.off")
        return !FileManager.default.fileExists(atPath: offFile)
    }

    @objc func handleToggleUpdateCheck() {
        let offFile = (config.cfgDir as NSString).appendingPathComponent("update-check.off")
        if isUpdateCheckEnabled() {
            try? "".write(toFile: offFile, atomically: true, encoding: .utf8)
            notify("Автопроверка обновлений выключена")
        } else {
            try? FileManager.default.removeItem(atPath: offFile)
            notify("Автопроверка обновлений включена")
        }
    }

    func checkClientUpdateAsync(manual: Bool = false) {
        DispatchQueue.global(qos: manual ? .userInitiated : .background).async { [weak self] in
            guard let self = self else { return }
            if !manual && !self.isUpdateCheckEnabled() {
                return
            }
            let localVer = self.readLocalVersion()
            let st = self.readUpdateState()
            let now = Int(Date().timeIntervalSince1970)
            let checkInterval = 12 * 3600

            if !manual && (now - st.checkedAt) < checkInterval {
                let avail = (!st.latest.isEmpty && self.isVersionGreater(st.latest, than: localVer)) ? st.latest : nil
                DispatchQueue.main.async {
                    self.availableClientUpdate = avail
                }
                return
            }

            guard let url = URL(string: "https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION") else { return }
            var req = URLRequest(url: url, timeoutInterval: 5.0)
            req.httpMethod = "GET"

            let sem = DispatchSemaphore(value: 0)
            var remoteVer = ""
            let task = self.client.session.dataTask(with: req) { data, response, _ in
                defer { sem.signal() }
                if let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode),
                   let data = data, let text = String(data: data, encoding: .utf8) {
                    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                    if self.parseVersion(trimmed) != nil {
                        remoteVer = trimmed
                    }
                }
            }
            task.resume()
            _ = sem.wait(timeout: .now() + 5.5)

            if remoteVer.isEmpty {
                let avail = (!st.latest.isEmpty && self.isVersionGreater(st.latest, than: localVer)) ? st.latest : nil
                DispatchQueue.main.async {
                    self.availableClientUpdate = avail
                    if manual {
                        self.notify("Не удалось проверить обновления")
                    }
                }
                return
            }

            let hasUpdate = self.isVersionGreater(remoteVer, than: localVer)
            var notified = st.notified
            let shouldNotify = hasUpdate && (manual || notified != remoteVer)
            if shouldNotify {
                notified = remoteVer
            }
            self.writeUpdateState(checkedAt: now, latest: remoteVer, notified: notified)

            DispatchQueue.main.async {
                self.availableClientUpdate = hasUpdate ? remoteVer : nil
                if shouldNotify {
                    self.notify("Доступно обновление mihomo-lite v\(remoteVer) (текущая v\(localVer))")
                } else if manual {
                    self.notify("У вас последняя версия mihomo-lite (v\(localVer))")
                }
            }
        }
    }

    @objc func handleCheckUpdates() {
        checkClientUpdateAsync(manual: true)
    }

    func startMihomoService() {
        let brew = FileManager.default.fileExists(atPath: "/opt/homebrew/bin/brew") ? "/opt/homebrew/bin/brew" : "/usr/local/bin/brew"
        let autostartOff = FileManager.default.fileExists(atPath: (config.cfgDir as NSString).appendingPathComponent("autostart.off"))
        let sub = autostartOff ? "run" : "start"
        runAdminShell("\(brew) services \(sub) mihomo") { [weak self] ok in
            guard ok, let self else { return }
            DispatchQueue.global(qos: .userInitiated).async {
                var ready = false
                for _ in 0..<6 {
                    let config = self.client.requestJSON(path: "/configs", timeout: 1)
                    if let tun = config?["tun"] as? [String: Any],
                       tun["enable"] as? Bool == true, tun["auto-route"] as? Bool == true {
                        ready = true
                        break
                    }
                    Thread.sleep(forTimeInterval: 0.5)
                }
                self.refreshAsync()
                DispatchQueue.main.async {
                    self.notify(ready ? "VPN включён" : "Не удалось подтвердить запуск TUN")
                }
            }
        }
    }

    @objc func handleVpnOn() {
        let subFile = (config.cfgDir as NSString).appendingPathComponent("subscription.url")
        let cfgFile = (config.cfgDir as NSString).appendingPathComponent("config.yaml")
        guard FileManager.default.fileExists(atPath: subFile) else {
            startMihomoService()
            return
        }
        let sp = config.scriptPath
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/bin/zsh")
            task.arguments = ["-c", "source \"$1\" && VPN_UPDATE_TIMEOUT=5 vpn update", "_", sp]
            task.standardOutput = Pipe()
            task.standardError = Pipe()
            var ok = false
            do {
                try task.run()
                task.waitUntilExit()
                ok = (task.terminationStatus == 0)
            } catch {
                ok = false
            }
            DispatchQueue.main.async {
                if !ok {
                    if FileManager.default.fileExists(atPath: cfgFile) {
                        self.notify("Не удалось обновить подписку, запускаю со старым конфигом")
                    } else {
                        self.notify("Ошибка обновления подписки")
                        return
                    }
                }
                self.startMihomoService()
            }
        }
    }

    @objc func handleUpgradeClient() {
        let sp = config.scriptPath
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/bin/zsh")
            task.arguments = ["-c", "source \"$1\" && vpn upgrade client", "_", sp]
            task.standardOutput = Pipe()
            task.standardError = Pipe()
            var ok = false
            do {
                try task.run()
                task.waitUntilExit()
                ok = (task.terminationStatus == 0)
            } catch {
                ok = false
            }
            DispatchQueue.main.async {
                if ok {
                    self?.availableClientUpdate = nil
                    self?.notify("Клиент mihomo-lite обновлён")
                } else {
                    self?.notify("Ошибка обновления клиента (выполните: vpn upgrade)")
                }
            }
        }
    }

    @objc func handleVpnOff() {
        let brew = FileManager.default.fileExists(atPath: "/opt/homebrew/bin/brew") ? "/opt/homebrew/bin/brew" : "/usr/local/bin/brew"
        let autostartOff = FileManager.default.fileExists(atPath: (config.cfgDir as NSString).appendingPathComponent("autostart.off"))
        let plistCandidates = [
            "/Library/LaunchDaemons/sh.brew.mihomo.plist",
            "/Library/LaunchDaemons/homebrew.mxcl.mihomo.plist",
        ]
        let cmd: String
        if !autostartOff, let plist = plistCandidates.first(where: { FileManager.default.fileExists(atPath: $0) }) {
            cmd = "/bin/launchctl bootout system '\(plist)' 2>/dev/null || /bin/launchctl unload '\(plist)' 2>/dev/null || true"
        } else {
            cmd = "\(brew) services stop mihomo"
        }
        runAdminShell(cmd) { [weak self] ok in
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
                self?.refreshAsync()
                if ok { self?.notify("VPN выключен") }
            }
        }
    }

    @objc func handlePause() {
        switchMode("direct")
    }

    @objc func handleResume() {
        switchMode("rule")
    }

    @objc func handleSelectMode(_ sender: NSMenuItem) {
        guard let m = sender.representedObject as? String else { return }
        switchMode(m)
    }

    func switchMode(_ mode: String) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            self.client.saveMode(mode)
            _ = self.client.requestJSON(path: "/configs", method: "PATCH", body: ["mode": mode], timeout: 2.0)
            _ = self.client.requestJSON(path: "/connections", method: "DELETE", timeout: 2.0)
            self.refreshAsync(includeProxies: false)
        }
    }

    @objc func handleSelectNode(_ sender: NSMenuItem) {
        guard let node = sender.representedObject as? String, !state.group.isEmpty else { return }
        let group = state.group
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            let allowed = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))
            let enc = group.addingPercentEncoding(withAllowedCharacters: allowed) ?? group
            _ = self.client.requestJSON(path: "/proxies/\(enc)", method: "PUT", body: ["name": node], timeout: 3.0)
            _ = self.client.requestJSON(path: "/connections", method: "DELETE", timeout: 2.0)
            self.refreshAsync(includeProxies: true)
        }
    }

    @objc func handlePingGroup() {
        guard !state.group.isEmpty else { return }
        let group = state.group
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            let allowed = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))
            let enc = group.addingPercentEncoding(withAllowedCharacters: allowed) ?? group
            let ok = self.client.requestJSON(
                path: "/group/\(enc)/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000",
                timeout: 8.0
            ) != nil
            self.refreshAsync()
            DispatchQueue.main.async {
                self.notify(ok ? "Пинг серверов обновлён" : "Не удалось проверить пинг")
            }
        }
    }

    @objc func handleOpenUI() {
        let sec = client.readSecret()
        let urlStr = sec.isEmpty
            ? "http://127.0.0.1:9090/ui/"
            : "http://127.0.0.1:9090/ui/#/setup?hostname=127.0.0.1&port=9090&secret=\(sec)&http=true"
        if let url = URL(string: urlStr) {
            NSWorkspace.shared.open(url)
        }
    }

    @objc func handleUpdateSub() {
        let sp = config.scriptPath
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/bin/zsh")
            task.arguments = ["-c", "source \"$1\" && vpn update", "_", sp]
            task.standardOutput = Pipe()
            task.standardError = Pipe()
            var ok = false
            do {
                try task.run()
                task.waitUntilExit()
                ok = (task.terminationStatus == 0)
            } catch {
                ok = false
            }
            self?.refreshAsync()
            DispatchQueue.main.async {
                self?.notify(ok ? "Подписка обновлена" : "Ошибка обновления подписки")
            }
        }
    }

    @objc func handleQuit() {
        NSApp.terminate(nil)
    }
}

// MARK: - Main

guard acquireSingleInstanceLock() else {
    exit(0)
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = TrayAppDelegate(config: AppConfig.parse())
app.delegate = delegate
app.run()
