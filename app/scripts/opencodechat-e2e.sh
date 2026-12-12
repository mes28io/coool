#!/bin/sh
# OpenCode chats closed and reopened, end to end in the real app (app/src/selftestOpenCodeChat.ts, APP_SPEC
# "Ladder 3.9"), with the stand-in `opencode` (app/scripts/standin-acp.py: no model, no network, no account) inside
# coool's wall: a plan chat (read-only wall), a build chat (workspace-write wall) with an allowed edit, a refused
# protected edit and coool's `run` tool, the chat stopped and reopened from coool's own record (same session, same
# wall and mode), then Restore files only to before its first turn; then OpenCode chats as Ladder helpers of a Claude
# lead (APP_SPEC "Ladder 3.12": `spawn` with `chat: true`, build and plan, a declined question, `stop` and `wait`).
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/opencodechat-e2e.sh
#
# OpenCode chats are on in every build (APP_SPEC "Ladder 3.10"; nothing to set). One launch on a fresh HOME and
# repository under $OCCHAT_ROOT (default /private/tmp/coool-opencodechat-e2e). Run it in the sandbox Mac, never on the
# person's own: it launches coool, and it stops if a real OpenCode is installed in the account's home.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${OCCHAT_ROOT:-/private/tmp/coool-opencodechat-e2e}
NAME=coool-opencodechat-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
STANDIN="$HERE/standin-acp.py"
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-opencodechat-*|/tmp/coool-opencodechat-*) ;; *) echo "OCCHAT_ROOT must be under /tmp/coool-opencodechat-"; exit 1 ;; esac
[ -x /usr/bin/python3 ] || { echo "the stand-in needs /usr/bin/python3"; exit 1; }

rm -rf "$ROOT"
mkdir -p "$ROOT"
# Physical paths: the wall and the policy resolve the project on disk (/tmp is a link to /private/tmp).
ROOT=$(cd "$ROOT" && pwd -P)
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/shots" "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
cp "$STANDIN" "$ROOT/bin/opencode"
chmod +x "$ROOT/bin/"*

# coool's wall finds `opencode` in the account's own home (the password database), not $HOME, and the stand-in keeps
# its sessions where OpenCode would (~/.local/share/opencode, the account's): the stand-in is planted at the first
# place the wall looks and everything it left is removed at the end. Never over a real install (a file there that
# isn't this stand-in, or a real OpenCode elsewhere in the home): then the run stops.
RH=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')
for p in .opencode/bin/opencode .local/bin/opencode .bun/bin/opencode .npm-global/bin/opencode; do
  if [ -e "$RH/$p" ] && ! cmp -s "$STANDIN" "$RH/$p"; then echo "$RH/$p exists and isn't the stand-in: run this in the sandbox Mac"; exit 1; fi
done
PLANTED=""
[ -e "$RH/.opencode/bin/opencode" ] || PLANTED="$RH/.opencode/bin/opencode"
[ -d "$RH/.opencode" ] || PLANTED="$PLANTED $RH/.opencode"
[ -d "$RH/.local/share/opencode" ] || PLANTED="$PLANTED $RH/.local/share/opencode"
PLANTED="$PLANTED $RH/.local/share/opencode/standin-acp"
unplant() { for f in $PLANTED; do rm -rf "$f"; done; }
trap unplant EXIT
mkdir -p "$RH/.opencode/bin"
cp "$STANDIN" "$RH/.opencode/bin/opencode"
chmod +x "$RH/.opencode/bin/opencode"
rm -rf "$RH/.local/share/opencode/standin-acp"

cp "$BIN" "$ROOT/app/$NAME"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
echo "# repo" > "$W/README.md"
echo "plan me" > "$W/note.txt"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" add -A
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" -c user.name=t -c user.email=t@example.invalid commit -q -m init

rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
LOG="$ROOT/logs/opencode-chat.log"
STORE="$ROOT/acp-chats"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_SELFTEST_ACP_STORE="$STORE" \
  COOOL_SELFTEST=opencode-chat COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_SIZE=1280x760 \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
APP=$!

FAILS=0
fail() { echo "FAIL $*"; FAILS=$((FAILS + 1)); }
# Whether a running stand-in is in the wall <form>: the wall's own arguments are gone from the process list once it has
# started the program, so the stand-in finds out what it may write and says so (standin-acp.py `probe_wall`).
WALLS="$RH/.local/share/opencode/standin-acp/walls"
walled() {
  for p in $(pgrep -f "$RH/.opencode/bin/opencode acp" 2>/dev/null); do
    [ "$(cat "$WALLS/$p" 2>/dev/null)" = "$1" ] && return 0
  done
  return 1
}
unwalled() { grep -l unwalled "$WALLS"/* >/dev/null 2>&1; }
seen=""
check() { # <marker>
  case "$1" in
    PLAN-DONE)
      [ -e "$W/out.txt" ] && fail "a plan chat wrote out.txt"
      walled read-only || fail "no read-only wall around the plan chat"
      walled workspace-write && fail "a workspace-write wall during the plan chat" ;;
    BUILD-DONE)
      [ "$(cat "$W/out.txt" 2>/dev/null)" = "hello" ] || fail "out.txt after the allowed edit: $(cat "$W/out.txt" 2>/dev/null || echo missing)"
      [ -e "$W/AGENTS.md" ] && fail "AGENTS.md was written"
      [ "$(cat "$W/built.txt" 2>/dev/null)" = "built" ] || fail "built.txt from coool's run tool: $(cat "$W/built.txt" 2>/dev/null || echo missing)"
      walled workspace-write || fail "no workspace-write wall around the build chat"
      ls "$STORE"/opencode-*/record.json >/dev/null 2>&1 || fail "no record in coool's store" ;;
    REOPENED)
      walled workspace-write || fail "the reopened chat isn't in a workspace-write wall"
      walled read-only && fail "a read-only wall still running after the plan chat stopped" ;;
    EDITED-AGAIN)
      [ "$(cat "$W/out.txt" 2>/dev/null)" = "hello again" ] || fail "out.txt after the reopened chat's edit: $(cat "$W/out.txt" 2>/dev/null || echo missing)" ;;
    REWIND-FILES-BACK)
      [ -e "$W/out.txt" ] && fail "out.txt still there after the rewind to before turn 1"
      [ -e "$W/built.txt" ] && fail "built.txt still there after the rewind to before turn 1"
      [ "$(cat "$W/note.txt" 2>/dev/null)" = "plan me" ] || fail "note.txt changed" ;;
    OCHELPERS-DONE)
      # The build helper (an OpenCode chat spawned by a Claude lead, APP_SPEC "Ladder 3.12") wrote out.txt again.
      [ "$(cat "$W/out.txt" 2>/dev/null)" = "hello" ] || fail "out.txt after the OpenCode build helper: $(cat "$W/out.txt" 2>/dev/null || echo missing)"
      [ -e "$W/AGENTS.md" ] && fail "AGENTS.md was written" ;;
  esac
  unwalled && fail "a stand-in ran outside coool's wall"
  echo "checked $1"
}
i=0
while [ $i -lt 1600 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  kill -0 $APP 2>/dev/null || { echo "the app exited early (see $ROOT/logs/app.out)"; break; }
  for m in PLAN-DONE BUILD-DONE REOPENED EDITED-AGAIN REWIND-FILES-BACK OCHELPERS-DONE; do
    case " $seen " in *" $m "*) continue ;; esac
    if grep -q "$m" "$LOG" 2>/dev/null; then seen="$seen $m"; check "$m"; fi
  done
  sleep 0.25
  i=$((i + 1))
done
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
cat "$LOG" 2>/dev/null || true
sleep 1
# No stand-in may outlive the app, and every marker was reached.
if pgrep -f "$RH/.opencode/bin/opencode|$ROOT/bin/opencode" >/dev/null; then fail "a stand-in outlived the app"; fi
for m in PLAN-DONE BUILD-DONE REOPENED EDITED-AGAIN REWIND-FILES-BACK OCHELPERS-DONE; do
  case " $seen " in *" $m "*) ;; *) fail "never reached $m" ;; esac
done
grep -q '^.*FAIL' "$LOG" && exit 1
grep -q ' END$' "$LOG" || exit 1
[ "$FAILS" -eq 0 ] || exit 1
echo "screenshots: $ROOT/shots"
