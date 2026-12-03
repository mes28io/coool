#!/bin/sh
# The 3D panel (APP_SPEC "3D panel (Davids View)"; self-test scenario `view3d`, app/src/selftestView3d.ts), in the real
# app with the stand-in engine (app/scripts/view3d/fake-davids.py as `davids`) and the stand-in Claude CLI of
# app/scripts/readme-shots: no model, no Blender, no network, no account.
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/view3d-e2e.sh
#
# Everything lives under $VIEW3D_ROOT (default /private/tmp/coool-view3d-e2e): a throwaway HOME, the test folder, the
# stand-ins, logs and screenshots. The window stays off screen (COOOL_SELFTEST_BACKGROUND=1). It launches a second
# coool: run it on a machine where that is fine (a sandbox Mac), not beside a coool you are using. Only this run's
# processes are stopped.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${VIEW3D_ROOT:-/private/tmp/coool-view3d-e2e}
case "$ROOT" in /private/tmp/coool-view3d-*|/tmp/coool-view3d-*) ;; *) echo "VIEW3D_ROOT must be under /tmp/coool-view3d-"; exit 1 ;; esac
NAME=coool-view3d-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
command -v python3 >/dev/null || { echo "the stand-ins need python3"; exit 1; }

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/cabin"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/shots" "$ROOT/logs" "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
cp "$HERE/view3d/fake-davids.py" "$ROOT/bin/davids"
chmod +x "$ROOT/bin/claude" "$ROOT/bin/codex" "$ROOT/bin/davids"
# The engine's add-on as coool reads it (the stock CLAUDE.md / AGENTS.md text and a stock skill), in the throwaway home.
A="$H/.davids/blender/davids_bridge"
mkdir -p "$A/templates" "$A/skills/blender-modelling"
printf '# {name}\n\nThis folder is a 3D project made with Davids (Blender). Treat it like a code project.\n\n<!-- davids-docs 3 -->\n' > "$A/templates/AGENTS.md"
printf -- '---\nname: blender-modelling\ndescription: Use when modelling.\n---\n# Modelling\n' > "$A/skills/blender-modelling/SKILL.md"
cp "$BIN" "$ROOT/app/$NAME"
rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"

LOG="$ROOT/logs/view3d.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=view3d COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_BACKGROUND="${VIEW3D_BACKGROUND:-1}" COOOL_DAVIDS_BIN="$ROOT/bin/davids" COOOL_VIEW3D_IDLE_MS=1500 \
  FAKE_DAVIDS_LOG="$ROOT/logs/engine.log" FAKE_DAVIDS_EXEC=1 COOOL_JUDGE_AI="${COOOL_JUDGE_AI:-fits}" COOOL_VIEW3D_NO_WALL=1 \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
APP=$!
i=0
while [ $i -lt 240 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  if ! kill -0 $APP 2>/dev/null; then echo "the app exited early (see $ROOT/logs/app.out)"; break; fi
  sleep 1
  i=$((i + 1))
done
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
grep -E 'PASS|FAIL|WARN|SUMMARY' "$LOG" || cat "$LOG"
echo "--- engine lifecycle"
cat "$ROOT/logs/engine.log" 2>/dev/null || true

# The stand-ins end once their pipes close; any left are this run's own (their path is under $ROOT).
i=0
while [ $i -lt 10 ] && ps -axo command= | grep -F "$ROOT/" | grep -qv grep; do sleep 1; i=$((i + 1)); done
for p in $(ps -axo pid=,command= | grep -F "$ROOT/" | grep -v grep | awk '{print $1}'); do kill "$p" 2>/dev/null || true; done
left=$(ps -axo pid=,command= | grep -F "$ROOT/" | grep -v grep || true)
[ -z "$left" ] && echo "cleanup: nothing left running" || { echo "still running:"; echo "$left"; }
# Every engine the run started also stopped (start / stop lines pair up).
starts=$(grep -c '^start ' "$ROOT/logs/engine.log" 2>/dev/null || echo 0)
stops=$(grep -c '^stop ' "$ROOT/logs/engine.log" 2>/dev/null || echo 0)
echo "engines: $starts started, $stops stopped"
echo "shots: $ROOT/shots"
[ "${VIEW3D_KEEP:-0}" = 1 ] || rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
grep -q 'fail=0' "$LOG" && [ "$starts" = "$stops" ]
