#!/bin/sh
# A helper that needs the person, end to end in the real app (app/src/selftestHelperAsk.ts), with the stand-in CLI
# (no model, no network, no account): claude from app/scripts/readme-shots. The lead (Accept edits, Ladder on) spawns
# a Claude helper; coool's judge allows the helper's harmless copy (run by coool's own file helper with a single-use
# grant, `coool --coool-safe-fs <grant id>`), its `rm -rf` waits for the person, the lead's `wait` comes back with needs_you, and
# Allow once on the card under the lead's wait answers it.
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/helperask-e2e.sh
#
# One launch on a fresh HOME and repository under $ASK_ROOT (default /private/tmp/coool-helperask-e2e). Run it in the
# sandbox Mac, never on the person's own: it launches coool. Takes about a minute (the wait's 20 s grace is real).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${ASK_ROOT:-/private/tmp/coool-helperask-e2e}
NAME=coool-helperask-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-helperask-*|/tmp/coool-helperask-*) ;; *) echo "ASK_ROOT must be under /tmp/coool-helperask-"; exit 1 ;; esac

rm -rf "$ROOT"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/shots"
# Physical paths: the judge resolves the project and the tool results on disk (/tmp is a link to /private/tmp).
ROOT=$(cd "$ROOT" && pwd -P)
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/"*
cp "$BIN" "$ROOT/app/$NAME"
# The helper's tool results and its session record go under the account's own ~/.claude (coool's judge and file
# helper take the home folder from the user database, never $HOME): this run's project folder there is removed at
# the end. Grants are written in the account's ~/Library/Application Support/coool/safe-fs-grants.
RH=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')
KEY=$(printf %s "$W" | sed 's/[^A-Za-z0-9]/-/g')
case "$KEY" in -private-tmp-coool-helperask-*|-tmp-coool-helperask-*) ;; *) echo "unexpected project key $KEY"; exit 1 ;; esac
trap 'rm -rf "$RH/.claude/projects/$KEY"' EXIT
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
echo "# repo" > "$W/README.md"

rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
LOG="$ROOT/logs/helper-ask.log"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST=helper-ask COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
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
[ -s "$H/standin.err" ] && { echo "stand-in errors:"; cat "$H/standin.err"; }
# The copy landed, the old renders are gone (the person allowed it from the lead's card).
[ -f "$W/renders/hero.png" ] || { echo "FAIL no renders/hero.png"; exit 1; }
[ ! -e "$W/renders/old" ] || { echo "FAIL renders/old is still there"; exit 1; }
# The copy's grant was used (renamed away, read and removed by the helper).
G="$RH/Library/Application Support/coool/safe-fs-grants"
if [ -d "$G" ] && find "$G" -name '*.json' -newer "$ROOT/bin/claude" | grep -q .; then echo "FAIL an unused grant is left in $G"; exit 1; fi
grep -q '^.*FAIL' "$LOG" && exit 1
grep -q ' END$' "$LOG" || exit 1
echo "screenshots: $ROOT/shots"
