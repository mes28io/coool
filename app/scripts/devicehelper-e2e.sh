#!/bin/sh
# A computer-use helper on the lead's devices end to end in the real app (app/src/selftestDeviceHelper.ts, APP_SPEC
# "Ladder 3.17"), with the stand-in CLIs (no model, no network, no account): claude and codex from
# app/scripts/readme-shots. The stand-in codex is "signed in" and lists gpt-6.1-terra; its helper turn lists the tools
# of the `coool-device` server coool gave it. Never real credentials.
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/devicehelper-e2e.sh
#
# One launch on a fresh HOME and repository under $DEV_ROOT (default /private/tmp/coool-devicehelper-e2e). Run it in
# the sandbox Mac, never on the person's own: it launches coool.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${DEV_ROOT:-/private/tmp/coool-devicehelper-e2e}
NAME=coool-devicehelper-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-devicehelper-*|/tmp/coool-devicehelper-*) ;; *) echo "DEV_ROOT must be under /tmp/coool-devicehelper-"; exit 1 ;; esac

rm -rf "$ROOT"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/shots"
ROOT=$(cd "$ROOT" && pwd -P)
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/"*
cp "$BIN" "$ROOT/app/$NAME"
: > "$H/.standin-signed-in"
cat > "$H/.standin-codex-models" <<'JSON'
{"models":[{"slug":"gpt-6.2-astra","display_name":"GPT-6.2-Astra","visibility":"list","input_modalities":["text","image"]},{"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol","visibility":"list","input_modalities":["text","image"]},{"slug":"gpt-6.1-terra","display_name":"GPT-6.1 Terra","visibility":"list","input_modalities":["text","image"]},{"slug":"gpt-6-luna","display_name":"GPT-6-Luna","visibility":"list","input_modalities":["text","image"]}]}
JSON
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
echo "# repo" > "$W/README.md"

rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
LOG="$ROOT/logs/device-helper.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=device-helper COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_SIZE=1280x760 COOOL_PILOT_HAIKU=off \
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
[ -s "$H/standin.err" ] && { echo "stand-in errors:"; cat "$H/standin.err"; }
grep -q '^.*FAIL' "$LOG" && exit 1
grep -q ' END$' "$LOG" || exit 1
echo "screenshots: $ROOT/shots"
