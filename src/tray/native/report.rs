use std::{io::Write, process::Stdio};

pub(super) fn window(title: &str, body: &str, edit: bool) -> Result<Option<String>, &'static str> {
    const FAILED: &str = "Не удалось открыть окно";
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args(["-l", "JavaScript", "-e", include_str!("report.js")]);
        cmd
    };
    #[cfg(windows)]
    let mut command = {
        let mut cmd = crate::windows::hidden("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            include_str!("report.ps1"),
        ]);
        cmd
    };
    let mut child = command
        .env("ML_TITLE", title)
        .env("ML_EDIT", if edit { "1" } else { "0" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let sent = child.stdin.take().ok_or(FAILED)?.write_all(body.as_bytes());
    let result = child.wait_with_output().map_err(|_| FAILED)?;
    if sent.is_err() || !result.status.success() {
        return Err(FAILED);
    }
    if !edit || result.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice::<String>(&result.stdout)
        .map(|s| Some(s.replace("\r\n", "\n")))
        .map_err(|_| FAILED)
}
