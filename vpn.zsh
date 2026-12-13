# Lightweight mihomo VPN (TUN mode) for macOS & Linux (zsh/bash, zero external dependencies)
if [ -n "${ZSH_VERSION:-}" ]; then
  eval '_VPN_SCRIPT_PATH="${(%):-%x}"'
elif [ -n "${BASH_VERSION:-}" ]; then
  _VPN_SCRIPT_PATH="${BASH_SOURCE[0]}"
fi

if [ -n "${_VPN_SCRIPT_PATH:-}" ]; then
  _VPN_BASE_DIR="$(cd "$(dirname "$_VPN_SCRIPT_PATH")" 2>/dev/null && pwd)"
  # Absolute path: it is embedded into launchd agents and passed to the tray
  _VPN_SCRIPT_PATH="$_VPN_BASE_DIR/$(basename "$_VPN_SCRIPT_PATH")"
else
  _VPN_BASE_DIR="$HOME/Developments/mihomo-lite"
fi
_VPN_LOADED=0

_vpn_load_modules() {
  [ "${_VPN_LOADED:-0}" -eq 1 ] && return 0
  local _m
  for _m in api presets config rules system; do
    if [ ! -f "$_VPN_BASE_DIR/lib/$_m.zsh" ]; then
      echo "Ошибка: не найден модуль $_VPN_BASE_DIR/lib/$_m.zsh"
      return 1
    fi
    # shellcheck disable=SC1090
    . "$_VPN_BASE_DIR/lib/$_m.zsh" || return 1
  done
  _VPN_LOADED=1
}

vpn() {
  _vpn_load_modules || return 1

  local os
  os="$(uname -s)"
  local cfg_dir="/opt/homebrew/etc/mihomo"
  if [ "$os" = "Darwin" ] && [ ! -d "/opt/homebrew" ]; then
    cfg_dir="/usr/local/etc/mihomo"
  elif [ "$os" = "Linux" ]; then
    cfg_dir="/etc/mihomo"
  fi

  case "${1:-status}" in
    on)         shift; _vpn_cmd_on "$os" "$cfg_dir" "$@" ;;
    off)        _vpn_cmd_off "$os" "$cfg_dir" ;;
    restart)    _vpn_cmd_restart "$os" "$cfg_dir" ;;
    status)     _vpn_cmd_status "$cfg_dir" ;;
    add)
      if [ -z "${2:-}" ]; then
        echo "Использование: vpn add <URL-подписки>"
        return 1
      fi
      local selected_preset=""
      if [ ! -f "$cfg_dir/preset.txt" ] && [ ! -f "$cfg_dir/subscription.url" ] && [ -t 0 ]; then
        echo ""
        echo "Выберите набор правил маршрутизации:"
        echo "  1) smart-ru — готовый пресет (.ru напрямую, YouTube/Discord/TG/AI через VPN, реклама/торренты) [по умолчанию]"
        echo "  2) custom   — минимальная база для своих правил (только .ru напрямую, остальное настраиваете через vpn rule add)"
        echo "  3) provider — правила из самой подписки как есть"
        printf "Выбор [1/2/3]: "
        local p_choice=""
        read -r p_choice
        case "$p_choice" in
          2|custom)   selected_preset="custom" ;;
          3|provider) selected_preset="provider" ;;
          *)          selected_preset="smart-ru" ;;
        esac
      fi
      _vpn_update_and_reload "$cfg_dir" "$2" "$selected_preset"
      ;;
    update)
      if [ ! -f "$cfg_dir/subscription.url" ]; then
        echo "Ошибка: подписка не настроена. Сначала выполните: vpn add <URL>"
        return 1
      fi
      _vpn_update_and_reload "$cfg_dir"
      ;;
    preset)
      local sub="${2:-}"
      if [ -z "$sub" ]; then
        local cur
        cur="$(_vpn_get_preset "$cfg_dir")"
        echo "Текущий пресет: $cur"
        echo "Доступно: smart-ru, custom, provider"
        echo "Переключить: vpn preset <имя>"
        return 0
      fi
      case "$sub" in
        smart-ru|custom|provider)
          if [ -f "$cfg_dir/subscription.url" ]; then
            _vpn_update_and_reload "$cfg_dir" "" "$sub" || return 1
          else
            _vpn_save_preset "$cfg_dir" "$sub" || return 1
          fi
          echo "Пресет переключён на: $sub"
          ;;
        *)
          echo "Неизвестный пресет: $sub (доступно: smart-ru, custom, provider)"
          return 1
          ;;
      esac
      ;;
    mode)
      local m="${2:-}"
      if [ -z "$m" ]; then
        local cur_m
        cur_m="$(_vpn_curl_api "$cfg_dir" "http://127.0.0.1:9090/configs" 2>/dev/null | sed -n 's/.*"mode":"\([^"]*\)".*/\1/p')"
        echo "Текущий режим: ${cur_m:-unknown} (доступно: rule, global, direct)"
        return 0
      fi
      case "$m" in
        rule|global|direct)
          if pgrep -x mihomo >/dev/null 2>&1; then
            local sec
            sec="$(_vpn_get_secret "$cfg_dir")"
            if [ -z "$sec" ]; then
              echo "Ошибка: не найден API-секрет в $cfg_dir. Выполните vpn update."
              return 1
            fi
            if ! _vpn_curl_api "$cfg_dir" --max-time 4 -X PATCH "http://127.0.0.1:9090/configs" -H "Content-Type: application/json" -d "{\"mode\":\"$m\"}" >/dev/null; then
              echo "Не удалось переключить режим через API" >&2
              return 1
            fi
            _vpn_curl_api "$cfg_dir" --max-time 4 -X DELETE "http://127.0.0.1:9090/connections" >/dev/null 2>&1 || true
            if ! _vpn_save_mode "$cfg_dir" "$m"; then
              echo "Режим переключён, но сохранить его не удалось" >&2
              return 1
            fi
            echo "Режим переключён на: $m"
          else
            if ! _vpn_save_mode "$cfg_dir" "$m"; then
              echo "Не удалось сохранить режим" >&2
              return 1
            fi
            echo "Режим сохранён: $m (применится при запуске)"
          fi
          ;;
        *)
          echo "Неизвестный режим: $m (доступно: rule, global, direct)"
          return 1
          ;;
      esac
      ;;
    ping)       _vpn_api_ping "$cfg_dir" "${2:-}" ;;
    use)        _vpn_api_use "$cfg_dir" "${2:-}" "${3:-}" ;;
    trace|logs) _vpn_api_trace "$cfg_dir" "${2:-20}" ;;
    doctor)     _vpn_doctor "$cfg_dir" ;;
    ui)
      local sec ui_url="http://127.0.0.1:9090/ui/"
      sec="$(_vpn_get_secret "$cfg_dir")"
      if [ -n "$sec" ]; then
        ui_url="http://127.0.0.1:9090/ui/#/setup?hostname=127.0.0.1&port=9090&secret=$sec&http=true"
      fi
      if [ "$os" = "Darwin" ]; then
        open "$ui_url"
      else
        xdg-open "$ui_url" >/dev/null 2>&1 &
      fi
      ;;
    rule|rules) shift; _vpn_cmd_rule "$cfg_dir" "$@" ;;
    autostart)    shift; _vpn_cmd_autostart "$os" "$cfg_dir" "$@" ;;
    autoupdate)   shift; _vpn_cmd_autoupdate "$os" "$cfg_dir" "$@" ;;
    update-check) shift; _vpn_cmd_update_check "$os" "$cfg_dir" "$@" ;;
    tray)         shift; _vpn_cmd_tray "$os" "$cfg_dir" "$@" ;;
    upgrade)    shift; _vpn_cmd_upgrade "$os" "$cfg_dir" "$@" ;;
    uninstall)  _vpn_cmd_uninstall "$os" "$cfg_dir" ;;
    help|-h|--help) _vpn_help ;;
    *)
      echo "Неизвестная команда: $1"
      _vpn_help
      return 1
      ;;
  esac
}

if [ -n "${ZSH_VERSION:-}" ]; then
  _vpn_zsh_complete() {
    local -a cmds presets modes rules toggles
    cmds=(on off restart status add update ui ping use mode trace doctor preset rule autostart autoupdate update-check tray upgrade uninstall help)
    presets=(smart-ru custom provider)
    modes=(rule global direct)
    rules=(list add rm edit apply)
    toggles=(on off status)
    if (( CURRENT == 2 )); then
      compadd -a cmds
    elif (( CURRENT == 3 )); then
      case "${words[2]}" in
        on) compadd -- --no-update ;;
        preset) compadd -a presets ;;
        mode) compadd -a modes ;;
        rule|rules) compadd -a rules ;;
        autostart|autoupdate|update-check) compadd -a toggles ;;
        tray) compadd on off status autostart ;;
        upgrade) compadd client core ;;
      esac
    elif [ "$CURRENT" -eq 4 ] && { [ "${words[2]}" = "rule" ] || [ "${words[2]}" = "rules" ]; } && [ "${words[3]}" = "add" ]; then
      compadd direct vpn block ai yt tg ds games torrent
    elif [ "$CURRENT" -eq 4 ] && [ "${words[2]}" = "tray" ] && [ "${words[3]}" = "autostart" ]; then
      compadd -a toggles
    fi
  }
  if command -v compdef >/dev/null 2>&1; then
    compdef _vpn_zsh_complete vpn
  fi
elif [ -n "${BASH_VERSION:-}" ]; then
  _vpn_bash_complete() {
    local cur="${COMP_WORDS[COMP_CWORD]}"
    if [ "$COMP_CWORD" -eq 1 ]; then
      COMPREPLY=($(compgen -W "on off restart status add update ui ping use mode trace doctor preset rule autostart autoupdate update-check tray upgrade uninstall help" -- "$cur"))
    elif [ "$COMP_CWORD" -eq 2 ]; then
      case "${COMP_WORDS[1]}" in
        on) COMPREPLY=($(compgen -W "--no-update" -- "$cur")) ;;
        preset) COMPREPLY=($(compgen -W "smart-ru custom provider" -- "$cur")) ;;
        mode) COMPREPLY=($(compgen -W "rule global direct" -- "$cur")) ;;
        rule|rules) COMPREPLY=($(compgen -W "list add rm edit apply" -- "$cur")) ;;
        autostart|autoupdate|update-check) COMPREPLY=($(compgen -W "on off status" -- "$cur")) ;;
        tray) COMPREPLY=($(compgen -W "on off status autostart" -- "$cur")) ;;
        upgrade) COMPREPLY=($(compgen -W "client core" -- "$cur")) ;;
      esac
    elif [ "$COMP_CWORD" -eq 3 ] && [ "${COMP_WORDS[2]}" = "add" ]; then
      COMPREPLY=($(compgen -W "direct vpn block ai yt tg ds games torrent" -- "$cur"))
    elif [ "$COMP_CWORD" -eq 3 ] && [ "${COMP_WORDS[1]}" = "tray" ] && [ "${COMP_WORDS[2]}" = "autostart" ]; then
      COMPREPLY=($(compgen -W "on off status" -- "$cur"))
    fi
  }
  complete -F _vpn_bash_complete vpn
fi
