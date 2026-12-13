using System;
using System.Diagnostics;
using System.IO;

internal static class Launcher
{
    private static int Main(string[] args)
    {
        if (args.Length != 2 || !Path.IsPathRooted(args[1]) || !File.Exists(args[1]))
            return 2;

        string directory = Path.GetDirectoryName(typeof(Launcher).Assembly.Location);
        var start = new ProcessStartInfo
        {
            WorkingDirectory = directory,
            UseShellExecute = false,
            CreateNoWindow = true
        };

        if (args[0] == "core")
        {
            start.FileName = args[1];
            start.Arguments = "-d \"" + directory + "\"";
        }
        else if (args[0] == "tray")
        {
            if (args[1].EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            {
                start.FileName = args[1];
                start.Arguments = "\"" + directory + "\"";
            }
            else
            {
                start.FileName = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
                start.Arguments = "-NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File \""
                    + args[1] + "\" -MihomoDir \"" + directory + "\"";
            }
        }
        else
        {
            return 2;
        }

        try
        {
            using (Process child = Process.Start(start))
                return child == null ? 1 : 0;
        }
        catch (System.ComponentModel.Win32Exception error)
        {
            return error.NativeErrorCode;
        }
    }
}
