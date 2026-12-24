using System;
using System.Diagnostics;
using System.Drawing;
using System.Reflection;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Forms;

[assembly: AssemblyTitle("Установка Breeze")]
[assembly: AssemblyProduct("Breeze")]

class Setup : Form
{
    readonly Label status = new Label { Left = 24, Top = 65, Width = 420, Height = 50 };
    readonly ProgressBar progress = new ProgressBar { Left = 24, Top = 118, Width = 420, Height = 6 };
    readonly CheckBox service = new CheckBox {
        Left = 24, Top = 136, Width = 420, Height = 54, Checked = true,
        Text = "Установить службу VPN и оба ядра. Служба запускает VPN с системными правами без повторных запросов UAC."
    };
    readonly Button install = new Button { Left = 310, Top = 199, Width = 134, Height = 34, Text = "Установить" };

    Setup()
    {
        Text = "Установка Breeze";
        Font = SystemFonts.MessageBoxFont;
        AutoScaleMode = AutoScaleMode.Font;
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        ClientSize = new Size(468, 254);
        status.Text = "Клиент и ядро будут загружены из интернета. После установки Breeze появится в системном трее.";
        Controls.Add(new Label { Left = 22, Top = 18, AutoSize = true, Text = "Breeze",
                                 Font = new Font(Font.FontFamily, 18, FontStyle.Bold) });
        Controls.AddRange(new Control[] { status, progress, service, install });
        AcceptButton = install;
        FormClosing += (s, e) => { if (!install.Enabled && e.CloseReason == CloseReason.UserClosing) e.Cancel = true; };
        install.Click += async (s, e) => {
            if (progress.Value == 100) { Close(); return; }
            bool installService = service.Checked;
            service.Enabled = false;
            install.Enabled = false;
            progress.Style = ProgressBarStyle.Marquee;
            status.Text = "Загружаем и проверяем файлы. Это может занять несколько минут…";
            try {
                await Task.Run(() => RunInstaller(installService));
                progress.Style = ProgressBarStyle.Blocks;
                progress.Value = 100;
                status.Text = "Готово! Ищите значок Breeze рядом с часами или в списке скрытых значков.";
                install.Text = "Закрыть";
            } catch (Exception ex) {
                progress.Style = ProgressBarStyle.Blocks;
                status.Text = "Не удалось завершить установку.";
                service.Enabled = true;
                install.Text = "Повторить";
                MessageBox.Show(this, ex.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error);
            } finally { install.Enabled = true; }
        };
    }

    static void RunInstaller(bool installService)
    {
        // Read the bundled script from this executable without writing an executable script to TEMP.
        string command = @"
            $ErrorActionPreference = 'Stop'
            [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
            $reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
            try { $script = [scriptblock]::Create($reader.ReadToEnd().TrimStart([char]0xFEFF)) } finally { $reader.Dispose() }
            & $script -Desktop";
        if (installService) command += " -InstallService";
#if DEVELOP
        command += " -WindowsPreview";
#endif
        var start = new ProcessStartInfo {
            FileName = System.IO.Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe"),
            Arguments = "-NoProfile -NonInteractive -Command \"" + command + "\"",
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
            RedirectStandardError = true, StandardErrorEncoding = Encoding.UTF8
        };
        // Read from the running assembly. LoadFile can reject downloaded installers.
        using (var script = Assembly.GetExecutingAssembly().GetManifestResourceStream("install.ps1"))
        using (var child = Process.Start(start)) {
            // The tray can keep an inherited pipe open after PowerShell exits.
            // Drain errors concurrently, but never require EOF for success.
            var errors = child.StandardError.ReadToEndAsync();
            using (var input = child.StandardInput.BaseStream) {
                script.CopyTo(input);
            }
            child.WaitForExit();
            if (child.ExitCode != 0) {
                string error = errors.Wait(2000) ? errors.Result : null;
                throw new Exception(String.IsNullOrWhiteSpace(error) ? "Ошибка PowerShell " + child.ExitCode : error);
            }
        }
    }

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length == 1 && args[0] == "/quiet") {
            try { RunInstaller(false); return 0; }
            catch (Exception ex) { Console.Error.WriteLine(ex.Message); return 1; }
        }
        Application.EnableVisualStyles();
        Application.Run(new Setup());
        return 0;
    }
}
