#!/bin/sh
# Checks that a build of Dromedary starts and opens its window: starts.sh [PROGRAM]
# It needs a display and a session bus, and uses the demo, so it touches nobody's settings.
set -eu
program=${1:-dromedary}
log=$(mktemp)
trap 'rm -f "$log"' EXIT

# The first thing to break is a library whose version number changed.
libraries=$(ldd "$(command -v "$program")")
if echo "$libraries" | grep "not found"; then
    echo "Missing libraries: build and publish a new version." >&2
    exit 1
fi
"$program" --version

"$program" --demo > "$log" 2>&1 &
app=$!
# Without the app open, "status" answers too, but without a queue.
if gdbus wait --session --timeout 30 com.luisrioja.Dromedary.Demo && sleep 3 && kill -0 "$app" 2> /dev/null &&
    "$program" --demo status | grep '"up_next"'; then
    "$program" --demo quit
    wait "$app"
    echo "It starts, and it closes."
    exit 0
fi
echo "It doesn't start:" >&2
cat "$log" >&2
kill "$app" 2> /dev/null || true
exit 1
