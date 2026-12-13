// mihomo-lite: Native Windows system tray icon (zero external dependencies, .NET Framework 4.x WinForms)
using System;
using System.Collections;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Net;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;

namespace MihomoLiteTray
{
    internal static class NativeMethods
    {
        [DllImport("user32.dll", CharSet = CharSet.Auto)]
        internal static extern bool DestroyIcon(IntPtr handle);
    }

    internal sealed class TrayState
    {
        public bool Running;
        public bool ApiAvailable;
        public string Mode;
        public string Group;
        public string Server;
        public List<string> Nodes;
        public string Current;
        public Dictionary<string, int> Delays;

        public TrayState()
        {
            Mode = "rule";
            Group = "";
            Server = "";
            Nodes = new List<string>();
            Current = "";
            Delays = new Dictionary<string, int>();
        }
    }

    internal sealed class ClientUpdateState
    {
        public long CheckedAt;
        public string Latest;
        public string Notified;

        public ClientUpdateState()
        {
            Latest = "";
            Notified = "";
        }
    }

    internal sealed class TrayAppContext : ApplicationContext
    {
        private static readonly DateTime UnixEpoch = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        private static readonly UTF8Encoding Utf8NoBom = new UTF8Encoding(false);
        private static readonly Regex SecretRegex = new Regex("(?m)^secret:\\s*\"([^\"]+)\"", RegexOptions.Compiled);
        private static readonly Regex VersionRegex = new Regex("^\\d+\\.\\d+(\\.\\d+)?$", RegexOptions.Compiled);

        private readonly string _mihomoDir;
        private readonly string _vpnScriptPath;
        private readonly string _repoRoot;
        private readonly Mutex _mutex;

        private readonly Control _invoker;
        private readonly NotifyIcon _tray;
        private readonly ContextMenuStrip _menu;
        private readonly System.Windows.Forms.Timer _timer;

        private readonly Icon _iconActive;
        private readonly Icon _iconPaused;
        private readonly Icon _iconOff;

        private TrayState _state;
        private int _refreshInFlight;

        private string _availableClientUpdate;
        private int _updateCheckInFlight;
        private DateTime _lastUpdateCheckTick;

        public TrayAppContext(string mihomoDir, string vpnScriptPath, Mutex mutex)
        {
            _mihomoDir = mihomoDir;
            _vpnScriptPath = vpnScriptPath;
            _repoRoot = ResolveRepoRoot(vpnScriptPath);
            _mutex = mutex;

            _state = new TrayState();
            _availableClientUpdate = "";
            _lastUpdateCheckTick = DateTime.MinValue;

            _invoker = new Control();
            _invoker.CreateControl();

            _iconActive = CreateShieldIcon("#22C55E", "#FFFFFF");
            _iconPaused = CreateShieldIcon("#F59E0B", "#FFFFFF");
            _iconOff = CreateShieldIcon("#6B7280", "#FFFFFF");

            _menu = new ContextMenuStrip();
            _menu.Opening += OnMenuOpening;

            _tray = new NotifyIcon();
            _tray.Icon = _iconOff;
            _tray.Text = "mihomo-lite: проверка...";
            _tray.ContextMenuStrip = _menu;
            _tray.DoubleClick += OnTrayDoubleClick;
            _tray.Visible = true;

            _timer = new System.Windows.Forms.Timer();
            _timer.Interval = 5000;
            _timer.Tick += OnTimerTick;
            _timer.Start();

            RefreshStateAsync(true, null);
            CheckClientUpdateAsync(false);
        }

        private static string ResolveRepoRoot(string vpnScriptPath)
        {
            if (string.IsNullOrEmpty(vpnScriptPath))
                return "";
            try
            {
                string winDir = Path.GetDirectoryName(vpnScriptPath);
                if (!string.IsNullOrEmpty(winDir))
                {
                    DirectoryInfo parent = Directory.GetParent(winDir);
                    if (parent != null)
                        return parent.FullName;
                }
            }
            catch
            {
            }
            return "";
        }

        private static Icon CreateShieldIcon(string fillHex, string borderHex)
        {
            using (Bitmap bmp = new Bitmap(32, 32))
            {
                using (Graphics g = Graphics.FromImage(bmp))
                {
                    g.SmoothingMode = SmoothingMode.AntiAlias;
                    g.Clear(Color.Transparent);

                    PointF[] pts = new PointF[]
                    {
                        new PointF(16f, 2f),
                        new PointF(28f, 7f),
                        new PointF(27f, 17f),
                        new PointF(16f, 30f),
                        new PointF(5f, 17f),
                        new PointF(4f, 7f)
                    };

                    using (GraphicsPath path = new GraphicsPath())
                    using (SolidBrush brush = new SolidBrush(ColorTranslator.FromHtml(fillHex)))
                    using (Pen pen = new Pen(ColorTranslator.FromHtml(borderHex), 2.2f))
                    {
                        path.AddPolygon(pts);
                        g.FillPath(brush, path);
                        g.DrawPath(pen, path);
                    }
                }

                IntPtr hIcon = bmp.GetHicon();
                try
                {
                    using (Icon temp = Icon.FromHandle(hIcon))
                    {
                        return (Icon)temp.Clone();
                    }
                }
                finally
                {
                    NativeMethods.DestroyIcon(hIcon);
                }
            }
        }

        private void RunOnUi(Action action)
        {
            if (_invoker.IsDisposed || !_invoker.IsHandleCreated)
                return;
            try
            {
                if (_invoker.InvokeRequired)
                    _invoker.BeginInvoke(action);
                else
                    action();
            }
            catch
            {
            }
        }

        private void SetTooltip(string text)
        {
            if (string.IsNullOrEmpty(text))
                text = "mihomo-lite";
            if (text.Length > 63)
                text = text.Substring(0, 60) + "...";
            _tray.Text = text;
        }

        private void ShowNotice(string title, string body, ToolTipIcon icon)
        {
            RunOnUi(delegate
            {
                _tray.BalloonTipTitle = title;
                _tray.BalloonTipText = body;
                _tray.BalloonTipIcon = icon;
                _tray.ShowBalloonTip(2500);
            });
        }

        private void OnTimerTick(object sender, EventArgs e)
        {
            RefreshStateAsync(false, null);
            CheckClientUpdateAsync(false);
        }

        private void OnTrayDoubleClick(object sender, EventArgs e)
        {
            OpenWebUi();
        }

        private void OnMenuOpening(object sender, CancelEventArgs e)
        {
            // Refresh synchronously if fast, or use latest state and kick async refresh
            TrayState fresh = FetchState(true, _state);
            ApplyState(fresh);
            BuildMenu();
        }

        private void RefreshStateAsync(bool fetchProxies, Action onDone)
        {
            if (Interlocked.CompareExchange(ref _refreshInFlight, 1, 0) != 0)
                return;

            TrayState prev = _state;
            ThreadPool.QueueUserWorkItem(delegate
            {
                try
                {
                    TrayState next = FetchState(fetchProxies, prev);
                    RunOnUi(delegate
                    {
                        ApplyState(next);
                        if (onDone != null)
                            onDone();
                    });
                }
                finally
                {
                    Interlocked.Exchange(ref _refreshInFlight, 0);
                }
            });
        }

        private void ApplyState(TrayState next)
        {
            _state = next;
            if (!next.Running)
            {
                _tray.Icon = _iconOff;
                SetTooltip("mihomo-lite: Выключен");
            }
            else if (!next.ApiAvailable)
            {
                _tray.Icon = _iconPaused;
                SetTooltip("mihomo-lite: API недоступен");
            }
            else if (string.Equals(next.Mode, "direct", StringComparison.OrdinalIgnoreCase))
            {
                _tray.Icon = _iconPaused;
                SetTooltip("mihomo-lite: Пауза (Direct)");
            }
            else
            {
                _tray.Icon = _iconActive;
                string srv = !string.IsNullOrEmpty(next.Server) ? next.Server : next.Mode;
                SetTooltip("mihomo-lite: " + srv);
            }
        }

        private static bool IsMihomoRunning()
        {
            try
            {
                Process[] procs = Process.GetProcessesByName("mihomo");
                bool running = procs.Length > 0;
                for (int i = 0; i < procs.Length; i++)
                    procs[i].Dispose();
                return running;
            }
            catch
            {
                return false;
            }
        }

        private string GetSecret()
        {
            try
            {
                string sf = Path.Combine(_mihomoDir, "api.secret");
                if (File.Exists(sf))
                {
                    string v = File.ReadAllText(sf, Utf8NoBom).Trim();
                    if (!string.IsNullOrEmpty(v))
                        return v;
                }
            }
            catch
            {
            }

            try
            {
                string cfg = Path.Combine(_mihomoDir, "config.yaml");
                if (File.Exists(cfg))
                {
                    string content = File.ReadAllText(cfg, Utf8NoBom);
                    Match m = SecretRegex.Match(content);
                    if (m.Success)
                        return m.Groups[1].Value;
                }
            }
            catch
            {
            }

            return "";
        }

        private void SaveModeFile(string mode)
        {
            try
            {
                Directory.CreateDirectory(_mihomoDir);
                string mf = Path.Combine(_mihomoDir, "mode.txt");
                File.WriteAllText(mf, mode + "\n", Utf8NoBom);
            }
            catch
            {
            }
        }

        private string ApiRequest(string path, string method, string body, int timeoutMs)
        {
            string secret = GetSecret();
            HttpWebRequest req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:9090" + path);
            req.Method = method;
            req.Timeout = timeoutMs;
            req.ReadWriteTimeout = timeoutMs;
            req.Proxy = null;
            if (!string.IsNullOrEmpty(secret))
                req.Headers.Add("Authorization", "Bearer " + secret);

            if (!string.IsNullOrEmpty(body))
            {
                byte[] bytes = Utf8NoBom.GetBytes(body);
                req.ContentType = "application/json; charset=utf-8";
                req.ContentLength = bytes.Length;
                using (Stream reqStream = req.GetRequestStream())
                {
                    reqStream.Write(bytes, 0, bytes.Length);
                }
            }

            using (HttpWebResponse resp = (HttpWebResponse)req.GetResponse())
            using (Stream respStream = resp.GetResponseStream())
            {
                if (respStream == null)
                    return "";
                using (StreamReader reader = new StreamReader(respStream, Utf8NoBom))
                {
                    return reader.ReadToEnd();
                }
            }
        }

        private Dictionary<string, object> ApiGetJson(string path, int timeoutMs)
        {
            string raw = ApiRequest(path, "GET", null, timeoutMs);
            if (string.IsNullOrEmpty(raw))
                return null;
            JavaScriptSerializer serializer = new JavaScriptSerializer();
            serializer.MaxJsonLength = 8 * 1024 * 1024;
            return serializer.Deserialize<Dictionary<string, object>>(raw);
        }

        private static string ResolveGroupName(Dictionary<string, object> proxies)
        {
            if (proxies.ContainsKey("Зарубежные сайты"))
                return "Зарубежные сайты";
            if (proxies.ContainsKey("PROXY"))
                return "PROXY";

            foreach (KeyValuePair<string, object> kv in proxies)
            {
                if (kv.Key == "GLOBAL")
                    continue;
                Dictionary<string, object> item = kv.Value as Dictionary<string, object>;
                if (item == null)
                    continue;
                object typeObj;
                object allObj;
                if (item.TryGetValue("type", out typeObj) &&
                    string.Equals(typeObj as string, "Selector", StringComparison.Ordinal) &&
                    item.TryGetValue("all", out allObj) &&
                    allObj is IList)
                {
                    return kv.Key;
                }
            }
            return "GLOBAL";
        }

        private TrayState FetchState(bool fetchProxies, TrayState previous)
        {
            TrayState st = new TrayState();
            if (!IsMihomoRunning())
            {
                st.Running = false;
                st.Mode = "off";
                return st;
            }

            st.Running = true;
            if (previous != null)
            {
                st.Group = previous.Group;
                st.Server = previous.Server;
                st.Nodes = new List<string>(previous.Nodes);
                st.Current = previous.Current;
                st.Delays = new Dictionary<string, int>(previous.Delays);
            }

            try
            {
                Dictionary<string, object> cfg = ApiGetJson("/configs", 2000);
                st.ApiAvailable = true;
                object modeObj;
                if (cfg != null && cfg.TryGetValue("mode", out modeObj) && modeObj != null)
                    st.Mode = modeObj.ToString().ToLowerInvariant();
                else
                    st.Mode = "rule";

                if (fetchProxies || string.IsNullOrEmpty(st.Server))
                {
                    Dictionary<string, object> root = ApiGetJson("/proxies", 2000);
                    object proxiesObj;
                    if (root != null && root.TryGetValue("proxies", out proxiesObj))
                    {
                        Dictionary<string, object> proxies = proxiesObj as Dictionary<string, object>;
                        if (proxies != null)
                        {
                            string group = ResolveGroupName(proxies);
                            st.Group = group;
                            st.Nodes = new List<string>();
                            st.Current = "";
                            st.Delays = new Dictionary<string, int>();

                            object groupObj;
                            if (proxies.TryGetValue(group, out groupObj))
                            {
                                Dictionary<string, object> info = groupObj as Dictionary<string, object>;
                                if (info != null)
                                {
                                    object allObj;
                                    if (info.TryGetValue("all", out allObj))
                                    {
                                        IList allList = allObj as IList;
                                        if (allList != null)
                                        {
                                            for (int i = 0; i < allList.Count; i++)
                                            {
                                                if (allList[i] != null)
                                                    st.Nodes.Add(allList[i].ToString());
                                            }
                                        }
                                    }

                                    object nowObj;
                                    if (info.TryGetValue("now", out nowObj) && nowObj != null)
                                        st.Current = nowObj.ToString();
                                }
                            }

                            for (int i = 0; i < st.Nodes.Count; i++)
                            {
                                string node = st.Nodes[i];
                                object nodeObj;
                                if (!proxies.TryGetValue(node, out nodeObj))
                                    continue;
                                Dictionary<string, object> nodeMap = nodeObj as Dictionary<string, object>;
                                if (nodeMap == null)
                                    continue;
                                object histObj;
                                if (!nodeMap.TryGetValue("history", out histObj))
                                    continue;
                                IList histList = histObj as IList;
                                if (histList == null || histList.Count == 0)
                                    continue;
                                Dictionary<string, object> lastEntry = histList[histList.Count - 1] as Dictionary<string, object>;
                                if (lastEntry == null)
                                    continue;
                                object delayObj;
                                if (lastEntry.TryGetValue("delay", out delayObj) && delayObj != null)
                                {
                                    int delayVal;
                                    if (int.TryParse(delayObj.ToString(), out delayVal) && delayVal > 0)
                                        st.Delays[node] = delayVal;
                                }
                            }

                            string cur = group;
                            string last = group;
                            HashSet<string> visited = new HashSet<string>();
                            while (!string.IsNullOrEmpty(cur) && !visited.Contains(cur))
                            {
                                object curObj;
                                if (!proxies.TryGetValue(cur, out curObj))
                                    break;
                                Dictionary<string, object> curMap = curObj as Dictionary<string, object>;
                                if (curMap == null)
                                    break;
                                object nextNow;
                                if (!curMap.TryGetValue("now", out nextNow) || nextNow == null)
                                    break;
                                string nextStr = nextNow.ToString();
                                if (string.IsNullOrEmpty(nextStr))
                                    break;
                                visited.Add(cur);
                                last = nextStr;
                                cur = nextStr;
                            }
                            st.Server = last;
                        }
                    }
                }
            }
            catch
            {
                st.ApiAvailable = false;
            }

            return st;
        }

        private string GetLocalClientVersion()
        {
            if (string.IsNullOrEmpty(_repoRoot))
                return "0.0.0";
            try
            {
                string vf = Path.Combine(_repoRoot, "VERSION");
                if (File.Exists(vf))
                    return File.ReadAllText(vf, Utf8NoBom).Trim();
            }
            catch
            {
            }
            return "0.0.0";
        }

        private static bool IsVersionGreater(string remote, string local)
        {
            if (string.IsNullOrEmpty(remote) || string.IsNullOrEmpty(local))
                return false;
            try
            {
                Version rv = new Version(remote.Trim().TrimStart('v', 'V'));
                Version lv = new Version(local.Trim().TrimStart('v', 'V'));
                return rv > lv;
            }
            catch
            {
                return false;
            }
        }

        private bool IsUpdateCheckEnabled()
        {
            return !File.Exists(Path.Combine(_mihomoDir, "update-check.off"));
        }

        private ClientUpdateState ReadUpdateState()
        {
            ClientUpdateState res = new ClientUpdateState();
            string sf = Path.Combine(_mihomoDir, "client-update.state");
            if (!File.Exists(sf))
                return res;
            try
            {
                string[] lines = File.ReadAllLines(sf, Utf8NoBom);
                for (int i = 0; i < lines.Length; i++)
                {
                    string line = lines[i];
                    if (line.StartsWith("checked_at=", StringComparison.Ordinal))
                    {
                        long ts;
                        if (long.TryParse(line.Substring("checked_at=".Length).Trim(), out ts))
                            res.CheckedAt = ts;
                    }
                    else if (line.StartsWith("latest_version=", StringComparison.Ordinal))
                    {
                        res.Latest = line.Substring("latest_version=".Length).Trim();
                    }
                    else if (line.StartsWith("notified_version=", StringComparison.Ordinal))
                    {
                        res.Notified = line.Substring("notified_version=".Length).Trim();
                    }
                }
            }
            catch
            {
            }
            return res;
        }

        private void WriteUpdateState(long checkedAt, string latest, string notified)
        {
            try
            {
                Directory.CreateDirectory(_mihomoDir);
                string sf = Path.Combine(_mihomoDir, "client-update.state");
                string body = "checked_at=" + checkedAt + "\nlatest_version=" + latest + "\nnotified_version=" + notified + "\n";
                File.WriteAllText(sf, body, Utf8NoBom);
            }
            catch
            {
            }
        }

        private static long NowUnixSeconds()
        {
            return (long)(DateTime.UtcNow - UnixEpoch).TotalSeconds;
        }

        private void CheckClientUpdateAsync(bool manual)
        {
            if (!manual && !IsUpdateCheckEnabled())
                return;

            string localVer = GetLocalClientVersion();
            ClientUpdateState st = ReadUpdateState();
            long now = NowUnixSeconds();

            if (!manual && (now - st.CheckedAt) < (12 * 3600))
            {
                if (!string.IsNullOrEmpty(st.Latest) && IsVersionGreater(st.Latest, localVer))
                    _availableClientUpdate = st.Latest;
                else
                    _availableClientUpdate = "";
                return;
            }

            if (!manual && (DateTime.UtcNow - _lastUpdateCheckTick).TotalMinutes < 30.0)
                return;

            if (Interlocked.CompareExchange(ref _updateCheckInFlight, 1, 0) != 0)
                return;

            _lastUpdateCheckTick = DateTime.UtcNow;

            ThreadPool.QueueUserWorkItem(delegate
            {
                try
                {
                    string remoteVer = "";
                    using (WebClient wc = new WebClient())
                    {
                        wc.Encoding = Utf8NoBom;
                        wc.Headers.Add("User-Agent", "mihomo-lite");
                        remoteVer = wc.DownloadString("https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION").Trim();
                    }

                    if (!VersionRegex.IsMatch(remoteVer))
                    {
                        if (manual)
                            ShowNotice("mihomo-lite", "Не удалось проверить обновления", ToolTipIcon.Warning);
                        return;
                    }

                    string curLocal = GetLocalClientVersion();
                    ClientUpdateState curState = ReadUpdateState();
                    long curNow = NowUnixSeconds();
                    bool hasUpdate = IsVersionGreater(remoteVer, curLocal);
                    string notified = curState.Notified;
                    bool shouldNotify = hasUpdate && (manual || !string.Equals(notified, remoteVer, StringComparison.Ordinal));
                    if (shouldNotify)
                        notified = remoteVer;

                    WriteUpdateState(curNow, remoteVer, notified);

                    if (hasUpdate)
                    {
                        _availableClientUpdate = remoteVer;
                        if (shouldNotify)
                            ShowNotice("mihomo-lite", "Доступно обновление v" + remoteVer + " (текущая v" + curLocal + ")", ToolTipIcon.Info);
                    }
                    else
                    {
                        _availableClientUpdate = "";
                        if (manual)
                            ShowNotice("mihomo-lite", "У вас последняя версия (v" + curLocal + ")", ToolTipIcon.Info);
                    }
                }
                catch
                {
                    if (manual)
                        ShowNotice("mihomo-lite", "Не удалось проверить обновления", ToolTipIcon.Warning);
                }
                finally
                {
                    Interlocked.Exchange(ref _updateCheckInFlight, 0);
                }
            });
        }

        private void OpenWebUi()
        {
            try
            {
                string sec = GetSecret();
                string url = !string.IsNullOrEmpty(sec)
                    ? "http://127.0.0.1:9090/ui/#/setup?hostname=127.0.0.1&port=9090&secret=" + Uri.EscapeDataString(sec) + "&http=true"
                    : "http://127.0.0.1:9090/ui/";
                Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
            }
            catch
            {
            }
        }

        private int RunPowerShellVpnCommand(string psBody)
        {
            if (string.IsNullOrEmpty(_vpnScriptPath) || !File.Exists(_vpnScriptPath))
                return 1;

            string escapedScript = _vpnScriptPath.Replace("'", "''");
            string fullCmd = ". '" + escapedScript + "'; " + psBody;
            string encoded = Convert.ToBase64String(Encoding.Unicode.GetBytes(fullCmd));

            ProcessStartInfo psi = new ProcessStartInfo();
            psi.FileName = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            psi.Arguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand " + encoded;
            psi.UseShellExecute = false;
            psi.CreateNoWindow = true;

            using (Process p = Process.Start(psi))
            {
                if (p == null)
                    return 1;
                p.WaitForExit();
                return p.ExitCode;
            }
        }

        private void StartDetachedPowerShellVpnCommand(string psBody)
        {
            if (string.IsNullOrEmpty(_vpnScriptPath) || !File.Exists(_vpnScriptPath))
                return;

            string escapedScript = _vpnScriptPath.Replace("'", "''");
            string fullCmd = ". '" + escapedScript + "'; " + psBody;
            string encoded = Convert.ToBase64String(Encoding.Unicode.GetBytes(fullCmd));

            ProcessStartInfo psi = new ProcessStartInfo();
            psi.FileName = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            psi.Arguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand " + encoded;
            psi.UseShellExecute = false;
            psi.CreateNoWindow = true;

            using (Process p = Process.Start(psi))
            {
            }
        }

        private void SwitchMode(string modeId, string failMessage)
        {
            ThreadPool.QueueUserWorkItem(delegate
            {
                try
                {
                    SaveModeFile(modeId);
                    ApiRequest("/configs", "PATCH", "{\"mode\":\"" + modeId + "\"}", 2000);
                    try { ApiRequest("/connections", "DELETE", null, 2000); } catch { }
                    RefreshStateAsync(!string.Equals(modeId, "direct", StringComparison.OrdinalIgnoreCase), null);
                }
                catch
                {
                    ShowNotice("mihomo-lite", failMessage, ToolTipIcon.Error);
                }
            });
        }

        private void BuildMenu()
        {
            _menu.Items.Clear();

            // 1. Status header
            string statusText;
            if (!_state.Running)
                statusText = "○ VPN: Выключен";
            else if (string.Equals(_state.Mode, "direct", StringComparison.OrdinalIgnoreCase))
                statusText = "⏸ VPN: Пауза (Direct)";
            else
                statusText = "● VPN: " + (!string.IsNullOrEmpty(_state.Server) ? _state.Server : _state.Mode);

            ToolStripMenuItem hdr = new ToolStripMenuItem(statusText);
            hdr.Enabled = false;
            _menu.Items.Add(hdr);
            _menu.Items.Add(new ToolStripSeparator());

            // 2. Connect / Pause toggle
            if (!_state.Running)
            {
                ToolStripMenuItem miOn = new ToolStripMenuItem("▶ Подключиться (vpn on)");
                miOn.Click += delegate
                {
                    ThreadPool.QueueUserWorkItem(delegate
                    {
                        RunPowerShellVpnCommand("vpn on | Out-Null");
                        RefreshStateAsync(true, null);
                    });
                };
                _menu.Items.Add(miOn);
            }
            else if (string.Equals(_state.Mode, "direct", StringComparison.OrdinalIgnoreCase))
            {
                ToolStripMenuItem miResume = new ToolStripMenuItem("▶ Продолжить VPN (Rule)");
                miResume.Click += delegate
                {
                    SwitchMode("rule", "Не удалось переключить режим");
                };
                _menu.Items.Add(miResume);
            }
            else
            {
                ToolStripMenuItem miPause = new ToolStripMenuItem("⏸ Пауза (Direct)");
                miPause.Click += delegate
                {
                    SwitchMode("direct", "Не удалось поставить на паузу");
                };
                _menu.Items.Add(miPause);
            }

            // 3. Server selector submenu
            if (_state.Running && !string.IsNullOrEmpty(_state.Group) && _state.Nodes.Count > 0)
            {
                string groupName = _state.Group;
                ToolStripMenuItem miSrv = new ToolStripMenuItem("Сменить сервер (" + groupName + ")");

                ToolStripMenuItem miPing = new ToolStripMenuItem("↻ Пинг серверов");
                miPing.Click += delegate
                {
                    ThreadPool.QueueUserWorkItem(delegate
                    {
                        try
                        {
                            string enc = Uri.EscapeDataString(groupName);
                            ApiRequest("/group/" + enc + "/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000", "GET", null, 8000);
                            RefreshStateAsync(true, null);
                            ShowNotice("mihomo-lite", "Пинг серверов обновлён", ToolTipIcon.Info);
                        }
                        catch
                        {
                            ShowNotice("mihomo-lite", "Не удалось проверить пинг", ToolTipIcon.Warning);
                        }
                    });
                };
                miSrv.DropDownItems.Add(miPing);
                miSrv.DropDownItems.Add(new ToolStripSeparator());

                for (int i = 0; i < _state.Nodes.Count; i++)
                {
                    string node = _state.Nodes[i];
                    int delay;
                    string label = (_state.Delays.TryGetValue(node, out delay) && delay > 0)
                        ? string.Format("{0}  ({1} ms)", node, delay)
                        : node;

                    ToolStripMenuItem item = new ToolStripMenuItem(label);
                    item.Checked = string.Equals(node, _state.Current, StringComparison.Ordinal);
                    string chosenNode = node;
                    item.Click += delegate
                    {
                        ThreadPool.QueueUserWorkItem(delegate
                        {
                            try
                            {
                                string enc = Uri.EscapeDataString(groupName);
                                Dictionary<string, string> payload = new Dictionary<string, string>();
                                payload["name"] = chosenNode;
                                string body = new JavaScriptSerializer().Serialize(payload);
                                ApiRequest("/proxies/" + enc, "PUT", body, 3000);
                                try { ApiRequest("/connections", "DELETE", null, 2000); } catch { }
                                RefreshStateAsync(true, null);
                            }
                            catch
                            {
                                ShowNotice("mihomo-lite", "Ошибка переключения сервера", ToolTipIcon.Error);
                            }
                        });
                    };
                    miSrv.DropDownItems.Add(item);
                }

                _menu.Items.Add(miSrv);
            }

            // 4. Mode submenu
            if (_state.Running)
            {
                ToolStripMenuItem miMode = new ToolStripMenuItem("Режим (" + _state.Mode + ")");
                string[,] modes = new string[,]
                {
                    { "rule",   "По правилам (Rule)" },
                    { "global", "Всё через VPN (Global)" },
                    { "direct", "Напрямую (Direct)" }
                };

                for (int i = 0; i < 3; i++)
                {
                    string modeId = modes[i, 0];
                    string modeTitle = modes[i, 1];
                    ToolStripMenuItem mItem = new ToolStripMenuItem(modeTitle);
                    mItem.Checked = string.Equals(_state.Mode, modeId, StringComparison.OrdinalIgnoreCase);
                    mItem.Click += delegate
                    {
                        SwitchMode(modeId, "Не удалось сменить режим");
                    };
                    miMode.DropDownItems.Add(mItem);
                }

                _menu.Items.Add(miMode);
            }

            _menu.Items.Add(new ToolStripSeparator());

            // 5. Web UI & Update
            ToolStripMenuItem miUi = new ToolStripMenuItem("Открыть Web UI");
            miUi.Click += delegate { OpenWebUi(); };
            _menu.Items.Add(miUi);

            ToolStripMenuItem miUpd = new ToolStripMenuItem("Обновить подписку");
            miUpd.Click += delegate
            {
                ThreadPool.QueueUserWorkItem(delegate
                {
                    string escapedDir = _mihomoDir.Replace("'", "''");
                    string ps = "$bin = (Get-Command mihomo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue); "
                        + "if (-not $bin) { $bin = Join-Path '" + escapedDir + "' 'mihomo.exe' }; "
                        + "$ok = Update-MihomoConfig -MihomoDir '" + escapedDir + "' -MihomoBin $bin; "
                        + "if ($ok) { Invoke-MihomoReload -MihomoDir '" + escapedDir + "' -CfgPath (Join-Path '" + escapedDir + "' 'config.yaml') | Out-Null; exit 0 } else { exit 1 }";
                    int code = RunPowerShellVpnCommand(ps);
                    if (code == 0)
                    {
                        RefreshStateAsync(true, null);
                        ShowNotice("mihomo-lite", "Подписка обновлена", ToolTipIcon.Info);
                    }
                    else
                    {
                        ShowNotice("mihomo-lite", "Ошибка обновления подписки", ToolTipIcon.Error);
                    }
                });
            };
            _menu.Items.Add(miUpd);

            if (!string.IsNullOrEmpty(_availableClientUpdate) &&
                IsVersionGreater(_availableClientUpdate, GetLocalClientVersion()))
            {
                ToolStripMenuItem miUpgrade = new ToolStripMenuItem("⬆ Обновить клиент (v" + _availableClientUpdate + ")");
                miUpgrade.Click += delegate
                {
                    string escapedDir = _mihomoDir.Replace("'", "''");
                    ShowNotice("mihomo-lite", "Обновляю клиент mihomo-lite...", ToolTipIcon.Info);
                    // Wait slightly so this tray process exits and unlocks mihomo-tray.exe before rebuild
                    string ps = "Start-Sleep -Milliseconds 400; "
                        + "$ok = Invoke-VpnUpgradeClient -MihomoDir '" + escapedDir + "' -ForceRestartTray; "
                        + "if (-not $ok) { Invoke-VpnTray -MihomoDir '" + escapedDir + "' -Arg 'on' | Out-Null }";
                    StartDetachedPowerShellVpnCommand(ps);
                    ShutdownAndExit();
                };
                _menu.Items.Add(miUpgrade);
            }
            else
            {
                ToolStripMenuItem miCheckUpd = new ToolStripMenuItem("Проверить обновления");
                miCheckUpd.Click += delegate { CheckClientUpdateAsync(true); };
                _menu.Items.Add(miCheckUpd);
            }

            ToolStripMenuItem miAutoCheck = new ToolStripMenuItem("Автопроверка обновлений");
            miAutoCheck.Checked = IsUpdateCheckEnabled();
            miAutoCheck.Click += delegate
            {
                string offFile = Path.Combine(_mihomoDir, "update-check.off");
                if (IsUpdateCheckEnabled())
                {
                    try
                    {
                        Directory.CreateDirectory(_mihomoDir);
                        File.WriteAllText(offFile, "", Utf8NoBom);
                        ShowNotice("mihomo-lite", "Автопроверка обновлений выключена", ToolTipIcon.Info);
                    }
                    catch
                    {
                    }
                }
                else
                {
                    try
                    {
                        if (File.Exists(offFile))
                            File.Delete(offFile);
                        ShowNotice("mihomo-lite", "Автопроверка обновлений включена", ToolTipIcon.Info);
                    }
                    catch
                    {
                    }
                }
            };
            _menu.Items.Add(miAutoCheck);

            _menu.Items.Add(new ToolStripSeparator());

            // 6. VPN Off & Close Tray
            if (_state.Running)
            {
                ToolStripMenuItem miOff = new ToolStripMenuItem("Выключить VPN (vpn off)");
                miOff.Click += delegate
                {
                    ThreadPool.QueueUserWorkItem(delegate
                    {
                        RunPowerShellVpnCommand("vpn off | Out-Null");
                        RefreshStateAsync(false, null);
                    });
                };
                _menu.Items.Add(miOff);
            }

            ToolStripMenuItem miExit = new ToolStripMenuItem("Закрыть иконку");
            miExit.Click += delegate { ShutdownAndExit(); };
            _menu.Items.Add(miExit);
        }

        private void ShutdownAndExit()
        {
            _timer.Stop();
            _tray.Visible = false;
            _tray.Dispose();
            _iconActive.Dispose();
            _iconPaused.Dispose();
            _iconOff.Dispose();
            _menu.Dispose();
            _invoker.Dispose();
            try { _mutex.ReleaseMutex(); } catch { }
            try { _mutex.Dispose(); } catch { }
            ExitThread();
        }
    }

    internal static class Program
    {
        [STAThread]
        private static void Main(string[] args)
        {
            try
            {
                ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072;
            }
            catch
            {
            }

            string mihomoDir = (args.Length >= 1 && !string.IsNullOrEmpty(args[0]))
                ? args[0]
                : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "mihomo");

            string vpnScriptPath = (args.Length >= 2 && !string.IsNullOrEmpty(args[1]))
                ? args[1]
                : "";

            bool createdNew;
            Mutex mutex = new Mutex(true, "Local\\mihomo-lite-tray", out createdNew);
            if (!createdNew)
            {
                mutex.Dispose();
                return;
            }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.Run(new TrayAppContext(mihomoDir, vpnScriptPath, mutex));
        }
    }
}
