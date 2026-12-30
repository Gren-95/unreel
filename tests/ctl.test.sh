#!/bin/bash
# Tests `dots-player ctl` against a real background player whose sound goes nowhere, on a session bus of its own.
#   cargo build --features silent && apps/player/tests/ctl.test.sh [target/debug/dots-player]
set -uo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
player=$(realpath "${1:-$here/../target/debug/dots-player}")
if [[ -z ${DOTS_TEST_DIR:-} ]]; then
    # Set before the bus starts, so nothing it starts comes near the real folders.
    DOTS_TEST_DIR=$(mktemp -d)
    export DOTS_TEST_DIR HOME="$DOTS_TEST_DIR/home" XDG_RUNTIME_DIR="$DOTS_TEST_DIR/run"
    export XDG_STATE_HOME="$DOTS_TEST_DIR/state" GIO_USE_VFS=local
    mkdir -p "$HOME" && mkdir -m 700 "$XDG_RUNTIME_DIR"
    exec dbus-run-session -- "$0" "$player"
fi

failed=0
ctl() { "$player" ctl "$@"; }
is() { ctl status --json 2>/dev/null | jq -e "$1" >/dev/null; }
finish() {
    ctl quit 2>/dev/null
    wait
    rm -rf "$DOTS_TEST_DIR"
}
trap finish EXIT
check() {
    local what=$1
    shift
    for _ in {1..60}; do
        "$@" && echo "ok   $what" && return
        sleep 0.05
    done
    echo "FAIL $what: $(ctl status --json 2>&1)"
    failed=1
}

out=$(ctl status 2>&1)
code=$?
check "no player is said and fails" test "$code:$out" = "1:dots-player: no player is running"

song="$DOTS_TEST_DIR/a & b #1.flac"
other="$DOTS_TEST_DIR/c.flac"
for file in "$song" "$other"; do
    gst-launch-1.0 -q audiotestsrc num-buffers=3000 ! audioconvert ! flacenc ! filesink location="$file" 2>/dev/null || exit 1
done
"$player" --no-window --volume 40 --speed 1.5 --repeat all --start 0:20 "$song" "$other" 2>/dev/null &
check "it starts as asked" is '.state == "playing" and .volume == 40 and .speed == 1.5 and .repeat == "all" and .position >= 20'
check "the file is told" is ".file == \"$song\""
ctl pause
check "pause" is '.state == "paused"'
ctl seek 0:05
check "seek to a time" is '.position == 5'
ctl seek +10
check "seek on" is '.position == 15'
ctl seek -5
check "seek back" is '.position == 10'
ctl volume +15%
check "volume up" is '.volume == 55'
ctl volume 20
check "volume" is '.volume == 20'
ctl speed 1
ctl repeat off
ctl shuffle on
check "speed, repeat and shuffle" is '.speed == 1 and .repeat == "off" and .shuffle'
ctl open "$other"
check "open" is ".file == \"$other\" and .state == \"playing\""
check "status for people" grep -q 'c' <(ctl status)
ctl --window pause 2>/dev/null
check "--window leaves the music alone" is '.state == "playing"'
ctl --music toggle
check "--music finds it" is '.state == "paused"'
ctl quit
check "quit" test "$(ctl status 2>&1)" = "dots-player: no player is running"
exit $failed
