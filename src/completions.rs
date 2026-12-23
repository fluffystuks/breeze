pub fn cmd_completions(shell: &str) -> i32 {
    let cores = if cfg!(any(unix, all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))) { "mihomo breeze meowz" } else { "mihomo" };
    let hours = "2 6 12 24 48 168";
    let service = if cfg!(windows) { " service" } else { "" };
    let upgrades = "client core breeze meowz";
    match shell.to_lowercase().as_str() {
        "zsh" => {
            println!(
                r#"#compdef vpn
_vpn_zsh_complete() {{
  local -a cmds presets modes rules toggles
  cmds=(on off restart status core add update ui ping use mode trace doctor preset rule autostart autoupdate update-check tray upgrade{service} uninstall completions version help)
  presets=(smart-ru smart-ru-lite custom provider)
  modes=(rule global direct)
  rules=(list add rm edit apply)
  toggles=(on off status)
  if (( CURRENT == 2 )); then
    compadd -a cmds
  elif (( CURRENT == 3 )); then
    case "${{words[2]}}" in
      on) compadd -- --no-update ;;
      status) compadd -- --ping ;;
      core) compadd {cores} ;;
      preset) compadd -a presets ;;
      mode) compadd -a modes ;;
      rule|rules) compadd -a rules ;;
      autoupdate) compadd on off status {hours} ;;
      autostart|update-check) compadd -a toggles ;;
      tray) compadd on off status autostart mode ;;
      service) compadd install remove status ;;
      upgrade) compadd {upgrades} ;;
      completions) compadd zsh bash powershell ;;
    esac
  elif [ "$CURRENT" -eq 4 ] && {{ [ "${{words[2]}}" = "rule" ] || [ "${{words[2]}}" = "rules" ]; }} && [ "${{words[3]}}" = "add" ]; then
    compadd direct vpn block ai yt tg ds games torrent
  elif [ "$CURRENT" -eq 4 ] && [ "${{words[2]}}" = "autoupdate" ] && [ "${{words[3]}}" = "on" ]; then
    compadd {hours}
  elif [ "$CURRENT" -eq 4 ] && [ "${{words[2]}}" = "tray" ] && [ "${{words[3]}}" = "mode" ]; then
    compadd native tweed
  elif [ "$CURRENT" -eq 4 ] && [ "${{words[2]}}" = "tray" ] && [ "${{words[3]}}" = "autostart" ]; then
    compadd -a toggles
  fi
}}
if command -v compdef >/dev/null 2>&1; then
  compdef _vpn_zsh_complete vpn
fi"#
            );
            0
        }
        "bash" => {
            println!(
                r#"_vpn_bash_complete() {{
  local cur="${{COMP_WORDS[COMP_CWORD]}}"
  if [ "$COMP_CWORD" -eq 1 ]; then
    COMPREPLY=($(compgen -W "on off restart status core add update ui ping use mode trace doctor preset rule autostart autoupdate update-check tray upgrade{service} uninstall completions version help" -- "$cur"))
  elif [ "$COMP_CWORD" -eq 2 ]; then
    case "${{COMP_WORDS[1]}}" in
      on) COMPREPLY=($(compgen -W "--no-update" -- "$cur")) ;;
      status) COMPREPLY=($(compgen -W "--ping" -- "$cur")) ;;
      core) COMPREPLY=($(compgen -W "{cores}" -- "$cur")) ;;
      preset) COMPREPLY=($(compgen -W "smart-ru smart-ru-lite custom provider" -- "$cur")) ;;
      mode) COMPREPLY=($(compgen -W "rule global direct" -- "$cur")) ;;
      rule|rules) COMPREPLY=($(compgen -W "list add rm edit apply" -- "$cur")) ;;
      autoupdate) COMPREPLY=($(compgen -W "on off status {hours}" -- "$cur")) ;;
      autostart|update-check) COMPREPLY=($(compgen -W "on off status" -- "$cur")) ;;
      tray) COMPREPLY=($(compgen -W "on off status autostart mode" -- "$cur")) ;;
      service) COMPREPLY=($(compgen -W "install remove status" -- "$cur")) ;;
      upgrade) COMPREPLY=($(compgen -W "{upgrades}" -- "$cur")) ;;
      completions) COMPREPLY=($(compgen -W "zsh bash powershell" -- "$cur")) ;;
    esac
  elif [ "$COMP_CWORD" -eq 3 ] && [ "${{COMP_WORDS[2]}}" = "add" ]; then
    COMPREPLY=($(compgen -W "direct vpn block ai yt tg ds games torrent" -- "$cur"))
  elif [ "$COMP_CWORD" -eq 3 ] && [ "${{COMP_WORDS[1]}}" = "autoupdate" ] && [ "${{COMP_WORDS[2]}}" = "on" ]; then
    COMPREPLY=($(compgen -W "{hours}" -- "$cur"))
  elif [ "$COMP_CWORD" -eq 3 ] && [ "${{COMP_WORDS[1]}}" = "tray" ] && [ "${{COMP_WORDS[2]}}" = "mode" ]; then
    COMPREPLY=($(compgen -W "native tweed" -- "$cur"))
  elif [ "$COMP_CWORD" -eq 3 ] && [ "${{COMP_WORDS[1]}}" = "tray" ] && [ "${{COMP_WORDS[2]}}" = "autostart" ]; then
    COMPREPLY=($(compgen -W "on off status" -- "$cur"))
  fi
}}
complete -F _vpn_bash_complete vpn"#
            );
            0
        }
        "powershell" | "ps1" | "pwsh" => {
            println!(
                r#"Register-ArgumentCompleter -Native -CommandName vpn -ScriptBlock {{
  param($wordToComplete, $commandAst, $cursorPosition)
  $tokens = @($commandAst.CommandElements | ForEach-Object {{ $_.Extent.Text }})
  $idx = $tokens.Count
  if (-not $wordToComplete) {{ $idx++ }}
  $list = @()
  if ($idx -le 2) {{
    $list = @("on","off","restart","status","core","add","update","ui","ping","use","mode","trace","doctor","preset","rule","autostart","autoupdate","update-check","tray","upgrade","uninstall","completions","version","help")
    if ("{service}".Trim()) {{ $list += "service" }}
  }} elseif ($idx -eq 3) {{
    switch ($tokens[1].ToLower()) {{
      "on"           {{ $list = @("--no-update") }}
      "status"       {{ $list = @("--ping") }}
      "core"         {{ $list = "{cores}".Split(" ") }}
      "preset"       {{ $list = @("smart-ru","smart-ru-lite","custom","provider") }}
      "mode"         {{ $list = @("rule","global","direct") }}
      "rule"         {{ $list = @("list","add","rm","edit","apply") }}
      "rules"        {{ $list = @("list","add","rm","edit","apply") }}
      "autostart"    {{ $list = @("on","off","status") }}
      "autoupdate"   {{ $list = "on off status {hours}".Split(" ") }}
      "update-check" {{ $list = @("on","off","status") }}
      "tray"         {{ $list = @("on","off","status","autostart","mode") }}
      "service"      {{ $list = @("install","remove","status") }}
      "upgrade"      {{ $list = "{upgrades}".Split(" ") }}
      "completions"  {{ $list = @("zsh","bash","powershell") }}
    }}
  }} elseif ($idx -eq 4) {{
    if ($tokens[1] -in @("rule","rules") -and $tokens[2] -eq "add") {{
      $list = @("direct","vpn","block","ai","yt","tg","ds","games","torrent")
    }} elseif ($tokens[1] -eq "autoupdate" -and $tokens[2] -eq "on") {{
      $list = "{hours}".Split(" ")
    }} elseif ($tokens[1] -eq "tray" -and $tokens[2] -eq "mode") {{
      $list = @("native","tweed")
    }} elseif ($tokens[1] -eq "tray" -and $tokens[2] -eq "autostart") {{
      $list = @("on","off","status")
    }}
  }}
  $list | Where-Object {{ $_ -like "$wordToComplete*" }} | ForEach-Object {{
    [System.Management.Automation.CompletionResult]::new($_, $_, "ParameterValue", $_)
  }}
}}"#
            );
            0
        }
        _ => {
            eprintln!("Использование: vpn completions <zsh|bash|powershell>");
            1
        }
    }
}
