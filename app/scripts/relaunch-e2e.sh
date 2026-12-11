#!/bin/sh
# When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"; self-test scenario `relaunch`,
# app/src/selftestRelaunch.ts), in the real app with the stand-in CLIs of app/scripts/readme-shots (no model, no
# network, no account):
#
#   1. coool starts a chat in a chat host of the run's own; the host watches the app. SIGKILL.
#   2. The host reopens it: the notice, the chat taken in again. SIGKILL.
#   3. Reopened again, in safe start (two unexpected closes in ten minutes); "Start normally". SIGKILL.
#   4. Not reopened: the loop guard (two relaunches in ten minutes already).
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/relaunch-e2e.sh
#
# Run it in a sandbox (the lead's VM), never on the person's own Mac while they work: it launches the debug app three
# times (in the background, off screen). Everything lives under $RELAUNCH_ROOT (default
# /private/tmp/coool-host-relaunch-e2e): a throwaway HOME, the test folder, the host's folder, logs and screenshots.
# Only this run's processes are stopped.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${RELAUNCH_ROOT:-/private/tmp/coool-host-relaunch-e2e}
case "$ROOT" in /private/tmp/coool-host-*|/tmp/coool-host-*) ;; *) echo "RELAUNCH_ROOT must be under /tmp/coool-host-"; exit 1 ;; esac
NAME=coool-relaunch-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/notes"
HOSTDIR="$ROOT/host"
LOG="$ROOT/logs/relaunch.log"
LIFE="$W/.coool-lifecycle"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/shots" "$ROOT/logs" "$W"
echo '{}' > "$W/.mcp.json"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/claude" "$ROOT/bin/codex"
cp "$BIN" "$ROOT/app/$NAME"
rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"

fails=0
ok() { echo "PASS $1"; }
bad() { echo "FAIL $1"; fails=$((fails + 1)); }

# The first launch is this script's child; the later ones are the chat host's (it inherits this environment).
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=relaunch COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_BACKGROUND=1 COOOL_CHAT_HOST_DIR="$HOSTDIR" COOOL_TEST_RELAUNCH=1 \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &

# Every launch starts the self-test log afresh (selftest.rs empties COOOL_SELFTEST_LOG): its lines are gathered into
# $ALL as they appear (each line carries its time, so a line already gathered is never added twice).
ALL="$ROOT/logs/all-launches.log"
: > "$ALL"
gather() {
  [ -f "$LOG" ] || return 0
  while IFS= read -r line; do grep -qxF -- "$line" "$ALL" || printf '%s\n' "$line" >> "$ALL"; done < "$LOG"
}
ready() { gather; grep -c 'RELAUNCH-READY' "$ALL" 2>/dev/null || true; }
# Waits for the n-th RELAUNCH-READY line; prints it.
wait_ready() { # <n> <seconds>
  i=0
  while [ $i -lt "$2" ]; do
    if [ "$(ready)" -ge "$1" ]; then grep 'RELAUNCH-READY' "$ALL" | sed -n "${1}p"; return 0; fi
    sleep 1
    i=$((i + 1))
  done
  return 1
}
kill_line() { # SIGKILL the pid a READY line names
  p=$(echo "$1" | sed -n 's/.*pid=\([0-9]*\).*/\1/p')
  [ -n "$p" ] && kill -9 "$p" 2>/dev/null || true
}

if l=$(wait_ready 1 180); then ok "first launch: a hosted chat, watched ($l)"; kill_line "$l"; else bad "first launch never got ready"; fi
if l=$(wait_ready 2 120); then
  case "$l" in *relaunched=true*safe=none*) ok "reopened by the chat host after a kill ($l)" ;; *) bad "second launch: $l" ;; esac
  kill_line "$l"
else bad "not reopened after the first kill"; fi
if l=$(wait_ready 3 120); then
  case "$l" in *relaunched=true*safe=two_unclean*) ok "reopened in safe start after the second kill ($l)" ;; *) bad "third launch: $l" ;; esac
  kill_line "$l"
else bad "not reopened after the second kill"; fi
# The third kill within ten minutes: never reopened.
sleep 25
if [ "$(ready)" -ge 4 ] || ps -axo command= | grep -F "$ROOT/app/$NAME" | grep -v -- "--coool-" | grep -qv grep; then
  bad "reopened a third time (the loop guard)"
else
  ok "the third unexpected close in ten minutes is not reopened"
fi
grep -q 'not relaunched (two relaunches' "$LIFE/breadcrumbs.log" 2>/dev/null && ok "the host's breadcrumb says why" || bad "no loop-guard breadcrumb"

echo "--- self-test log (every launch)"
gather
grep -E 'PASS|FAIL|WARN|SUMMARY|RELAUNCH-READY' "$ALL" || true
grep -q 'FAIL' "$ALL" && fails=$((fails + 1))

# Cleanup: the host this run started (its folder is ours), then anything left under $ROOT.
for f in "$HOSTDIR"/*.json; do
  [ -f "$f" ] || continue
  hp=$(sed -n 's/.*"pid": *\([0-9]*\).*/\1/p' "$f" | head -1)
  if [ -n "$hp" ] && ps -o command= -p "$hp" 2>/dev/null | grep -q -- "--coool-chat-host $HOSTDIR"; then kill "$hp" 2>/dev/null || true; fi
done
i=0
while [ $i -lt 10 ] && ps -axo command= | grep -F "$ROOT/" | grep -qv grep; do sleep 1; i=$((i + 1)); done
for p in $(ps -axo pid=,command= | grep -F "$ROOT/" | grep -v grep | awk '{print $1}'); do kill "$p" 2>/dev/null || true; done
left=$(ps -axo pid=,command= | grep -F "$ROOT/" | grep -v grep || true)
[ -z "$left" ] && echo "cleanup: nothing left running" || { echo "still running:"; echo "$left"; }
echo "shots: $ROOT/shots; lifecycle record: $LIFE"
[ "${RELAUNCH_KEEP:-0}" = 1 ] || rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
echo "SUMMARY fails=$fails"
[ "$fails" = 0 ]
