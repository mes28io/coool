#!/bin/sh
# Ladder's `spawn` on OpenCode and Antigravity end to end in the real app (app/src/selftestLaneHelper.ts), with the
# stand-in CLIs (no model, no network, no account): claude from app/scripts/readme-shots, opencode and agy from
# app/scripts/lanehelper (installed where coool's lane wall looks for them, and on PATH for Ladder's status).
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/lanehelper-e2e.sh
#
# One launch on a fresh HOME and repository under $LANE_ROOT (default /private/tmp/coool-lanehelper-e2e). Run it in the
# sandbox Mac, never on the person's own: it launches coool.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${LANE_ROOT:-/private/tmp/coool-lanehelper-e2e}
NAME=coool-lanehelper-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-lanehelper-*|/tmp/coool-lanehelper-*) ;; *) echo "LANE_ROOT must be under /tmp/coool-lanehelper-"; exit 1 ;; esac

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/shots" "$W" "$H/.opencode/bin" "$H/.local/bin"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
for c in opencode agy; do cp "$HERE/lanehelper/$c" "$ROOT/bin/$c"; done
cp "$HERE/lanehelper/opencode" "$H/.opencode/bin/opencode"
cp "$HERE/lanehelper/agy" "$H/.local/bin/agy"
chmod +x "$ROOT/bin/"* "$H/.opencode/bin/opencode" "$H/.local/bin/agy"
# coool's lane wall finds the CLIs in the account's own home (getpwuid), not $HOME: the stand-ins go there too, and
# are removed at the end. Never over a real install (a file there that isn't this stand-in): then the run stops.
RH=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')
PLANTED=""
plant() { # <stand-in> <path under the account's home>
  if [ -e "$RH/$2" ] && ! cmp -s "$HERE/lanehelper/$1" "$RH/$2"; then echo "$RH/$2 exists and isn't the stand-in: run this in the sandbox Mac"; exit 1; fi
  [ -e "$RH/$2" ] || PLANTED="$PLANTED $RH/$2"
  mkdir -p "$(dirname "$RH/$2")"
  cp "$HERE/lanehelper/$1" "$RH/$2"
  chmod +x "$RH/$2"
}
AGYD="$RH/Library/Application Support/coool/agy"
AGYD_PLANTED=""
unplant() { for f in $PLANTED; do rm -f "$f"; done; [ -z "$AGYD_PLANTED" ] || rm -rf "$AGYD"; }
trap unplant EXIT
plant opencode .opencode/bin/opencode
plant agy .local/bin/agy
# coool's own Antigravity sign-in (APP_SPEC "Ladder 3.15"): a stand-in token in coool's login folder in the account's
# home (where the wall seeds every agy run from), removed at the end. Never over a real one.
if [ -e "$AGYD" ] && [ ! -e "$AGYD/.coool-e2e" ]; then echo "$AGYD exists (coool's own Antigravity sign-in): run this in the sandbox Mac"; exit 1; fi
AGYD_PLANTED=1
mkdir -p "$AGYD/login/.gemini/antigravity-cli"
: > "$AGYD/.coool-e2e"
printf 'STAND-IN-TOKEN' > "$AGYD/login/.gemini/antigravity-cli/antigravity-oauth-token"
chmod -R go-rwx "$AGYD"  # coool keeps its sign-in only in private folders
cp "$BIN" "$ROOT/app/$NAME"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
echo "# repo" > "$W/README.md"

rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
LOG="$ROOT/logs/lane-helper.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=lane-helper COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_SIZE=1280x760 \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
APP=$!
i=0
while [ $i -lt 1200 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  kill -0 $APP 2>/dev/null || { echo "the app exited early (see $ROOT/logs/app.out)"; break; }
  sleep 0.25
  i=$((i + 1))
done
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
cat "$LOG" 2>/dev/null || true
# No stand-in lane may outlive the app.
if pgrep -f "$H/.opencode/bin/opencode|$H/.local/bin/agy|$RH/.opencode/bin/opencode|$RH/.local/bin/agy" >/dev/null; then echo "FAIL a lane process outlived the app"; exit 1; fi
grep -q '^.*FAIL' "$LOG" && exit 1
grep -q ' END$' "$LOG" || exit 1
echo "screenshots: $ROOT/shots"
