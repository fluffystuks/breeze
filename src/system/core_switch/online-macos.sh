online() {
    code=$(/usr/bin/curl -q --noproxy '*' --silent --max-time 4 \
        --output /dev/null --write-out '%{http_code}' \
        https://www.gstatic.com/generate_204)
    [ "$?" -eq 0 ] && [ "$code" = 204 ]
}

# With no arguments this is a single probe for the tray.
if [ "$#" -eq 0 ]; then
    online
    exit "$?"
fi

autostart_plist=$1
shift
delay=3
while [ -f "$autostart_plist" ]; do
    if online; then
        [ -f "$autostart_plist" ] || exit 0
        exec "$@"
    fi
    /bin/sleep "$delay"
    delay=$((delay * 2))
    if [ "$delay" -gt 60 ]; then delay=60; fi
done
