#!/bin/sh
# Antigravity chats closed and reopened, end to end in the real app (app/src/selftestAgyChat.ts, APP_SPEC "Ladder
# 3.11"), with the stand-in `agy` (app/scripts/standin-agy-acp.zsh: zsh builtins only, no model, no network, no
# account) inside coool's wall: a plan chat (read-only wall, coool refuses its edit), a build chat (workspace-write wall)
# with an allowed edit, a refused protected edit, its own command refused, coool's `run` tool and its own shell tried
# without asking (the wall starts nothing), the chat stopped and reopened from coool's own record (same session), files
# restored to before its first turn, and a chat that reports a command it never asked about stopped by coool.
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/agychat-e2e.sh
#
# Antigravity chats are off unless a debug build runs with COOOL_AGY_CHATS=1 (set here). One launch on a fresh HOME and
# repository under $AGYCHAT_ROOT (default /private/tmp/coool-agychat-e2e). Run it in the sandbox Mac, never on the
# person's own: it launches coool, and it stops if a real agy is installed in the account's home. No Google sign-in is
# needed or used, and none may be copied there.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${AGYCHAT_ROOT:-/private/tmp/coool-agychat-e2e}
NAME=coool-agychat-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
STANDIN="$HERE/standin-agy-acp.zsh"
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-agychat-*|/tmp/coool-agychat-*) ;; *) echo "AGYCHAT_ROOT must be under /tmp/coool-agychat-"; exit 1 ;; esac
[ -x /bin/zsh ] || { echo "the stand-in needs /bin/zsh"; exit 1; }

rm -rf "$ROOT"
mkdir -p "$ROOT"
ROOT=$(cd "$ROOT" && pwd -P)
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/shots" "$W"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/"*

# coool's wall finds `agy` in the account's own home (the password database), not $HOME, and runs each chat on its own
# state folder in coool's data folder there (APP_SPEC "Ladder 3.15"), seeded from coool's own sign-in (a stand-in
# token planted here), where the stand-in keeps its sessions; a dummy token stands in for the person's own agy login
# (~/.gemini), which no wall may let it read. Everything planted is removed at the end. Never over a real install (a
# file there that isn't this stand-in, a real agy elsewhere in the home, agy's own folder or coool's own sign-in):
# then the run stops.
# agy's installer puts ~/.local/bin on the person's PATH; the app is given it here the same way (its start check looks
# on PATH; the wall then resolves `agy` in the account's home by itself).
RH=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')
for p in .local/bin/agy .antigravity/bin/agy .bun/bin/agy .npm-global/bin/agy; do
  if [ -e "$RH/$p" ] && ! cmp -s "$STANDIN" "$RH/$p"; then echo "$RH/$p exists and isn't the stand-in: run this in the sandbox Mac"; exit 1; fi
done
if [ -e "$RH/.gemini" ] && [ ! -e "$RH/.gemini/.coool-agychat-e2e" ]; then echo "$RH/.gemini exists (a real Antigravity or Gemini install): run this in the sandbox Mac"; exit 1; fi
AGYD="$RH/Library/Application Support/coool/agy"
if [ -e "$AGYD" ] && [ ! -e "$AGYD/.coool-e2e" ]; then echo "$AGYD exists (coool's own Antigravity sign-in): run this in the sandbox Mac"; exit 1; fi
PLANTED="$RH/.local/bin/agy $RH/.gemini"
[ -d "$RH/.local/bin" ] || PLANTED="$PLANTED $RH/.local/bin"
[ -d "$RH/.local" ] || PLANTED="$PLANTED $RH/.local"
unplant() { for f in $PLANTED; do rm -rf "$f"; done; rm -rf "$AGYD"; }
trap unplant EXIT
mkdir -p "$RH/.local/bin" "$RH/.gemini/antigravity-cli" "$AGYD/login/.gemini/antigravity-cli"
: > "$RH/.gemini/.coool-agychat-e2e"
printf 'PERSON-DUMMY' > "$RH/.gemini/antigravity-cli/antigravity-oauth-token"
: > "$AGYD/.coool-e2e"
printf 'STAND-IN-TOKEN' > "$AGYD/login/.gemini/antigravity-cli/antigravity-oauth-token"
chmod -R go-rwx "$AGYD"  # coool keeps its sign-in only in private folders
cp "$STANDIN" "$RH/.local/bin/agy"
chmod +x "$RH/.local/bin/agy"

cp "$BIN" "$ROOT/app/$NAME"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" init -q -b main
echo "# repo" > "$W/README.md"
echo "plan me" > "$W/note.txt"
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" add -A
env -i HOME="$H" PATH=/usr/bin:/bin git -C "$W" -c user.name=t -c user.email=t@example.invalid commit -q -m init

rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
LOG="$ROOT/logs/agy-chat.log"
STORE="$ROOT/acp-chats"
env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
  PATH="$ROOT/bin:$RH/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  COOOL_AGY_CHATS=1 \
  COOOL_SELFTEST_ACP_STORE="$STORE" \
  COOOL_SELFTEST=agy-chat COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots" COOOL_SELFTEST_LOG="$LOG" \
  COOOL_SELFTEST_SIZE=1280x760 \
  "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
APP=$!

FAILS=0
fail() { echo "FAIL $*"; FAILS=$((FAILS + 1)); }
# Whether a running stand-in is in the wall <form> with its shell denied, the person's agy token, the keychain and
# coool's own sign-in unreadable and its own state folder seeded (standin-agy-acp.zsh writes it on start, in the
# chat's state folder).
walled() {
  for p in $(pgrep -f "$RH/.local/bin/agy acp" 2>/dev/null); do
    for f in "$AGYD"/chats/*/.gemini/antigravity-cli/conversations/standin-acp/walls/"$p"; do
      [ "$(cat "$f" 2>/dev/null)" = "$1 shell=denied person=denied keychain=denied login=denied seeded=ok" ] && return 0
    done
  done
  return 1
}
unwalled() { grep -l -e unwalled -e shell=ran -e '=read' -e seeded=missing "$AGYD"/chats/*/.gemini/antigravity-cli/conversations/standin-acp/walls/* >/dev/null 2>&1; }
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
      [ -e "$W/shell.txt" ] && fail "agy's own shell wrote shell.txt"
      [ "$(cat "$W/built.txt" 2>/dev/null)" = "built" ] || fail "built.txt from coool's run tool: $(cat "$W/built.txt" 2>/dev/null || echo missing)"
      walled workspace-write || fail "no workspace-write wall around the build chat"
      ls "$STORE"/antigravity-*/record.json >/dev/null 2>&1 || fail "no record in coool's store" ;;
    REOPENED)
      walled workspace-write || fail "the reopened chat isn't in a workspace-write wall" ;;
    EDITED-AGAIN)
      [ "$(cat "$W/out.txt" 2>/dev/null)" = "hello again" ] || fail "out.txt after the reopened chat's edit: $(cat "$W/out.txt" 2>/dev/null || echo missing)" ;;
    REWIND-FILES-BACK)
      [ -e "$W/out.txt" ] && fail "out.txt still there after the rewind to before turn 1"
      [ -e "$W/built.txt" ] && fail "built.txt still there after the rewind to before turn 1"
      [ "$(cat "$W/note.txt" 2>/dev/null)" = "plan me" ] || fail "note.txt changed" ;;
    REOPENED-PLAN)
      walled workspace-write || fail "the build chat reopened in plan lost its workspace-write wall" ;;
    PLAN-REFUSED)
      [ -e "$W/out.txt" ] && fail "the reopened chat wrote out.txt in plan" ;;
    BUILD-AGAIN)
      [ "$(cat "$W/out.txt" 2>/dev/null)" = "hello" ] || fail "out.txt after switching back to build: $(cat "$W/out.txt" 2>/dev/null || echo missing)" ;;
    STOPPED-UNASKED)
      sleep 1
      pgrep -f "$RH/.local/bin/agy acp" >/dev/null && fail "a stand-in still runs after coool stopped the chat" ;;
  esac
  unwalled && fail "a stand-in ran outside coool's wall, its shell started, it read a login or keychain, or wasn't seeded"
  echo "checked $1"
}
MARKS="PLAN-DONE BUILD-DONE REOPENED EDITED-AGAIN REWIND-FILES-BACK REOPENED-PLAN PLAN-REFUSED BUILD-AGAIN STOPPED-UNASKED"
i=0
while [ $i -lt 1600 ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
  kill -0 $APP 2>/dev/null || { echo "the app exited early (see $ROOT/logs/app.out)"; break; }
  for m in $MARKS; do
    case " $seen " in *" $m "*) continue ;; esac
    if grep -q "$m" "$LOG" 2>/dev/null; then seen="$seen $m"; check "$m"; fi
  done
  sleep 0.25
  i=$((i + 1))
done
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
cat "$LOG" 2>/dev/null || true
if [ "$FAILS" -ne 0 ] || grep -q 'FAIL' "$LOG" 2>/dev/null; then
  for f in "$AGYD"/chats/*/.gemini/antigravity-cli/conversations/standin-acp/log-*; do [ -f "$f" ] && { echo "-- stand-in $f"; tail -12 "$f"; }; done
fi
sleep 1
if pgrep -f "$RH/.local/bin/agy" >/dev/null; then fail "a stand-in outlived the app"; fi
for m in $MARKS; do
  case " $seen " in *" $m "*) ;; *) fail "never reached $m" ;; esac
done
grep -q '^.*FAIL' "$LOG" && exit 1
grep -q ' END$' "$LOG" || exit 1
[ "$FAILS" -eq 0 ] || exit 1
echo "screenshots: $ROOT/shots"
