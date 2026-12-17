use std::io;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) fn show(message: &str) {
    // Pass text as data. Never interpolate it into a script or display raw errors
    // that may include a subscription URL.
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title \"mihomo-lite\"",
            "-e",
            "end run",
            "--",
            message,
        ]);
        cmd
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = std::process::Command::new("notify-send");
        cmd.args(["--app-name=mihomo-lite", "--", "mihomo-lite", message]);
        cmd
    };
    #[cfg(windows)]
    let mut command = {
        let mut cmd = crate::windows::hidden("powershell.exe");
        cmd.env("MIHOMO_NOTICE", message).args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
            $ErrorActionPreference = 'Stop'
            $manager = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime]
            $xml = $manager::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
            $text = $xml.GetElementsByTagName('text')
            $text.Item(0).InnerText = 'mihomo-lite'
            $text.Item(1).InnerText = $env:MIHOMO_NOTICE
            $toast = [Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType=WindowsRuntime]::new($xml)
            $manager::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe').Show($toast)
        "#,
        ]);
        cmd
    };
    std::thread::spawn(move || {
        if let Err(error) = send(&mut command, Duration::from_secs(10)) {
            eprintln!("Не удалось показать уведомление mihomo-lite: {error}");
        }
    });
}

// The desktop owns the banner. Only bound the lifetime of our delivery process.
fn send(command: &mut Command, timeout: Duration) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(io::Error::other(status.to_string())),
            Err(error) => break error,
            Ok(None) => {}
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break io::ErrorKind::TimedOut.into();
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    };
    let _ = child.kill();
    child.wait()?;
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(hang: bool) -> Command {
        #[cfg(unix)]
        let mut command = Command::new("/bin/sh");
        #[cfg(unix)]
        command.args(["-c", if hang { "exec sleep 30" } else { "exit 0" }]);
        #[cfg(windows)]
        let mut command = crate::windows::hidden("powershell.exe");
        #[cfg(windows)]
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            if hang {
                "Start-Sleep -Seconds 30"
            } else {
                "exit 0"
            },
        ]);
        command
    }

    #[test]
    fn notification_helper_exits_normally() {
        send(&mut helper(false), Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn stalled_notification_helper_is_terminated_and_reaped() {
        let start = Instant::now();
        let err = send(&mut helper(true), Duration::from_millis(150)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
