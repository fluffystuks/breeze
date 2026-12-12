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
        let mf = (cfgDir as NSString).appendingPathComponent("mode")
        try? (mode + "\n").write(toFile: mf, atomically: true, encoding: .utf8)
    }

    func isProcessRunning() -> Bool {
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
    }

    func refreshAsync(includeProxies: Bool = true, completion: (() -> Void)? = nil) {
        let prev = state
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self = self else { return }
            let newState = self.client.fetchState(includeProxies: includeProxies, previous: prev)
            DispatchQueue.main.async {
                self.state = newState
                self.updateIcon()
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
        let escaped = text.replacingOccurrences(of: "\"", with: "\\\"")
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

    @objc func handleVpnOn() {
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

    @objc func handleVpnOff() {
        let brew = FileManager.default.fileExists(atPath: "/opt/homebrew/bin/brew") ? "/opt/homebrew/bin/brew" : "/usr/local/bin/brew"
        runAdminShell("\(brew) services stop mihomo") { [weak self] ok in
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
            let enc = group.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? group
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
            let enc = group.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? group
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
            task.arguments = ["-c", "source \"\(sp)\" && vpn update"]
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
