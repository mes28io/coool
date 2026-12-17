#!/bin/sh
# Design mode (APP_SPEC "Design mode" and "Design panel"; self-test scenario `design`, app/src/selftestDesign.ts) in the real app
# with the stand-in Claude CLI of app/scripts/readme-shots: no model, no network, no account. The agent's side is
# played by the self-test calling the chat's own `coool-device` design tools (as its CLI would); the person's side
# by clicks in the panel.
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/design-e2e.sh
#
# Everything lives under $DESIGN_ROOT (default /private/tmp/coool-design-e2e): a throwaway HOME, the test project,
# the stand-ins, logs and screenshots. It launches a second coool: run it in the sandbox Mac, never beside a coool
# you are using. Only this run's processes are stopped.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${DESIGN_ROOT:-/private/tmp/coool-design-e2e}
case "$ROOT" in /private/tmp/coool-design-*|/tmp/coool-design-*) ;; *) echo "DESIGN_ROOT must be under /tmp/coool-design-"; exit 1 ;; esac
NAME=coool-design-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
command -v python3 >/dev/null || { echo "the stand-in CLI needs python3"; exit 1; }

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/studio"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/shots" "$ROOT/logs" "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/claude" "$ROOT/bin/codex"
# A small project: a page the import step opens from the project, and a git repository so the design file diffs.
cat > "$W/landing.html" <<'HTML'
<!doctype html><html><head><meta charset="utf-8"><title>Studio landing</title><style>
body{margin:0;font:16px -apple-system,system-ui,sans-serif;background:#f6f7f9;color:#14161a}
header{background:#14161a;color:#fff;padding:18px 32px;font-weight:700;font-size:20px}
main{padding:40px 32px;display:flex;gap:24px}
.card{background:#fff;border:1px solid #e3e6ea;border-radius:14px;padding:20px;width:260px;box-shadow:0 2px 8px rgba(0,0,0,.06)}
.card h2{margin:0 0 8px;font-size:18px}.btn{display:inline-block;margin-top:14px;background:#2f6bff;color:#fff;border-radius:10px;padding:10px 16px;font-weight:600}
</style></head><body><header>Studio</header><main>
<div class="card"><h2>Plan</h2><p>Sketch screens with your agent.</p><span class="btn">Start</span></div>
<div class="card"><h2>Build</h2><p>Export React or SwiftUI.</p><span class="btn">Export</span></div>
</main></body></html>
HTML
(cd "$W" && git init -q -b main && git -c user.name=e2e -c user.email=e2e@example.com commit -q --allow-empty -m init) || true
cp "$BIN" "$ROOT/app/$NAME"
rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"

LOG="$ROOT/logs/design.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=design COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_BACKGROUND="${DESIGN_BACKGROUND:-0}" \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
APP=$!
# The self-test's "outside edit" step asks for a shell rewrite of the open file (as an agent's plain file tool would).
(
  n=0
  while [ $n -lt 1200 ] && ! grep -q 'OUTSIDE-READY' "$LOG" 2>/dev/null; do sleep 0.1; n=$((n + 1)); done
  grep -q 'OUTSIDE-READY' "$LOG" 2>/dev/null && python3 - "$W/design/main.coool-design.json" <<'PY'
import re, sys
p = sys.argv[1]
t = open(p).read()
open(p, "w").write(re.sub(r"#F6F7F9", "#AB12CD", t, flags=re.I))
PY
) &
WATCH=$!
i=0
while [ $i -lt 600 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  if ! kill -0 $APP 2>/dev/null; then echo "the app exited early (see $ROOT/logs/app.out)"; break; fi
  sleep 1
  i=$((i + 1))
done
kill $WATCH 2>/dev/null || true
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
grep -E 'PASS|FAIL|WARN|SUMMARY|PERF' "$LOG" || cat "$LOG"

echo "--- the project after the run"
ls -la "$W/design" "$W/design/exports" 2>/dev/null || true
for f in "$W"/design/exports/*; do
  [ -f "$f" ] || continue
  case "$f" in *.png|*.jpg|*.pdf) echo "$f: $(wc -c < "$f") bytes, $(file -b "$f")" ;; *) echo "--- $f"; head -c 1400 "$f"; echo ;; esac
  # A PDF that macOS can draw is a real one: its page as a PNG next to the screenshots.
  case "$f" in *.pdf) sips -s format png "$f" --out "$ROOT/shots/export-pdf-page.png" >/dev/null 2>&1 && echo "PDF page drawn: $(sips -g pixelWidth -g pixelHeight "$ROOT/shots/export-pdf-page.png" | tail -2 | tr -s ' \n' ' ')" || echo "FAIL the PDF didn't draw" ;; esac
done
echo "--- git diff stat of the design file (it diffs as text)"
(cd "$W" && git add -N design 2>/dev/null; git diff --stat -- design | tail -3) || true
cp "$W"/design/*.coool-design.json "$ROOT/logs/" 2>/dev/null || true
cp -R "$W/design/exports" "$ROOT/logs/exports" 2>/dev/null || true

# The stand-ins end once their pipes close; any left are this run's own (their path is under $ROOT).
i=0
while [ $i -lt 10 ] && ps -axo command= | grep -F "$ROOT/" | grep -qv grep; do sleep 1; i=$((i + 1)); done
for p in $(ps -axo pid=,command= | grep -F "$ROOT/" | grep -v grep | awk '{print $1}'); do kill "$p" 2>/dev/null || true; done
echo "shots: $ROOT/shots"
[ "${DESIGN_KEEP:-0}" = 1 ] || rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
grep -q 'fail=0' "$LOG"
