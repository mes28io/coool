#!/bin/sh
# coool Remote, minor 3, end to end in the sandbox Mac: the real app (self-test scenario `remote3`,
# app/src/selftestRemote3.ts), the relay's real functions on a Convex backend on that very machine, the stand-in phone
# (remote/phone/e2e3.mjs), a stand-in for Apple's push service in it, and the stand-in Claude Code
# (app/scripts/readme-shots/standin-claude.py). No account, no model, no deployment.
#
#   COOOL_BIN=<self-test build> remote/e2e/sandbox.sh pack <folder>    on this Mac: makes <folder>/coool-remote3.tgz
#   sh coool-remote3/repo/remote/e2e/sandbox.sh run                    in the sandbox Mac, where that is unpacked
#
# COOOL_BIN: `pnpm -C app build && cargo build -p coool-app --features tauri/custom-protocol` (a debug build: only those
# take a relay on 127.0.0.1). `pack` needs `npm ci` done in remote/relay and remote/phone (or their node_modules in
# $E2E_MODULES/relay and /phone). `run` fetches Convex's local backend once (it stays in /private/tmp/coool-remote3-cache),
# launches coool, and refuses to do so outside a virtual machine. HOME is a throwaway one, Remote's keys are in the run's
# folder (never the Keychain), all under /private/tmp/coool-remote3-e2e. Takes about five minutes.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)

if [ "${1:-}" = pack ]; then
  OUT=${2:?"pack <folder>"}
  BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
  [ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
  mkdir -p "$OUT"
  T=$(mktemp -d)
  trap 'rm -rf "$T"' EXIT
  R="$T/coool-remote3/repo"
  mkdir -p "$R/app/scripts" "$R/remote"
  for d in relay phone; do
    rsync -a --exclude node_modules --exclude '.env*' --exclude .convex "$REPO/remote/$d" "$R/remote/"
    rsync -aL --exclude .cache "${E2E_MODULES:-$REPO/remote}/$d/node_modules" "$R/remote/$d/"
  done
  cp -R "$REPO/remote/e2e" "$R/remote/"
  cp -R "$REPO/app/scripts/readme-shots" "$REPO/app/scripts/media" "$R/app/scripts/"
  cp "$BIN" "$T/coool-remote3/coool"
  N=$(node -p 'require("fs").realpathSync(process.execPath)')
  lipo -thin arm64 "$N" -output "$T/coool-remote3/node" 2>/dev/null || cp "$N" "$T/coool-remote3/node"
  tar czf "$OUT/coool-remote3.tgz" -C "$T" coool-remote3
  echo "$OUT/coool-remote3.tgz"
  exit 0
fi
[ "${1:-}" = run ] || { sed -n '2,18p' "$0"; exit 64; }
[ "$(sysctl -n kern.hv_vmm_present)" = 1 ] || { echo "this launches coool: run it in the sandbox Mac"; exit 1; }

PACK=$(cd "$REPO/.." && pwd -P)
ROOT=/private/tmp/coool-remote3-e2e
CACHE=/private/tmp/coool-remote3-cache
HOSTDIR=/private/tmp/coool-host-remote3
NAME=coool-remote3-e2e
PORT=3310
APNS=3399

# Everything of this run has one of these folders in its command line.
ours() { ps -axo pid=,command= | grep -F -e "$ROOT/" -e "$CACHE/" -e "$HOSTDIR" | grep -v -e grep | awk '{print $1}'; }
stop() {
  for s in TERM KILL; do
    for p in $(ours); do kill -$s "$p" 2>/dev/null || true; done
    i=0
    while [ $i -lt 5 ] && [ -n "$(ours)" ]; do sleep 1; i=$((i + 1)); done
  done
  rm -rf "$HOSTDIR" "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
}
stop
trap stop EXIT
rm -rf "$ROOT"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/shots" "$ROOT/home" "$CACHE/home"
H="$ROOT/home"
W="$H/code/remote3-proj"
mkdir -p "$W/out"
python3 -I "$REPO/app/scripts/media/make-inputs.py" "$W" "$ROOT" > /dev/null
echo "# remote3" > "$W/README.md"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
cp "$REPO/app/scripts/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$REPO/app/scripts/readme-shots/standin-codex.py" "$ROOT/bin/codex"
cp "$PACK/node" "$ROOT/bin/node"
chmod +x "$ROOT/bin/"*
cp "$PACK/coool" "$ROOT/app/$NAME"
cp -R "$REPO/remote" "$ROOT/remote"

# The relay: its own functions, but for where a push goes.
R="$ROOT/remote/relay"
sed -i '' -e "s#https://api.sandbox.push.apple.com#http://127.0.0.1:$APNS#" -e "s#https://api.push.apple.com#http://127.0.0.1:1#" "$R/convex/apns.ts"
grep -q "sandbox: \"http://127.0.0.1:$APNS\", production: \"http://127.0.0.1:1\"" "$R/convex/apns.ts" || { echo "couldn't point the relay's pushes at the stand-in"; exit 1; }
CENV="HOME=$CACHE/home TMPDIR=/tmp PATH=$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin CONVEX_AGENT_MODE=anonymous CI=1"
(cd "$R" && exec env -i $CENV "$ROOT/bin/node" "$R/node_modules/convex/bin/main.js" dev --typecheck disable --local-cloud-port $PORT --local-site-port $((PORT + 1))) > "$ROOT/relay.log" 2>&1 &
i=0
until grep -q 'functions ready' "$ROOT/relay.log"; do
  i=$((i + 1))
  [ $i -lt 120 ] || { echo "the relay didn't start"; tail -30 "$ROOT/relay.log"; exit 1; }
  sleep 1
done

LOG="$ROOT/selftest.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" COOOL_MENUBAR_HIDDEN=1 COOOL_ATTACH_DIR="$ROOT/store" COOOL_CAPTURE_DIR="$ROOT/captures" \
  COOOL_CHAT_HOST_DIR="$HOSTDIR" COOOL_REMOTE_RELAY="http://127.0.0.1:$PORT" \
  COOOL_SELFTEST=remote3 COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_LOG="$LOG" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_BACKGROUND=1 \
  "$ROOT/app/$NAME" > "$ROOT/app.out" 2>&1 &
APP=$!
env -i $CENV HOME="$H" E2E_RELAY_DIR="$R" E2E_APNS_PORT=$APNS "$ROOT/bin/node" "$ROOT/remote/phone/e2e3.mjs" "$W" > "$ROOT/phone.log" 2>&1 &
i=0
while [ $i -lt 900 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  kill -0 $APP 2>/dev/null || { echo "the app exited early (see $ROOT/app.out)"; break; }
  sleep 1
  i=$((i + 1))
done
stop
cat "$LOG" 2>/dev/null || true
[ -s "$H/standin.err" ] && { echo "stand-in errors:"; cat "$H/standin.err"; }
[ -z "$(ours)" ] && echo "cleanup: nothing left running" || echo "still running: $(ours)"
echo "logs: $ROOT (selftest.log, phone.log, relay.log, app.out, shots)"
grep -q 'fail=0' "$LOG"
