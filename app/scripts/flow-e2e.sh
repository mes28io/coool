#!/bin/sh
# The flow features end to end in the real app (self-test scenarios `rewind`, `review-notes`, `triage` and
# `compare-refuse`, app/src/selftestFlow.ts), on a scratch git repository and a plain (non-git) folder, with the
# stand-in CLIs of app/scripts/readme-shots (no model, no network, no account):
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/flow-e2e.sh
#
# Everything lives under $FLOW_ROOT (default /private/tmp/coool-flow-e2e): a throwaway HOME, the repository at
# $HOME/code/repo, the plain folder at $HOME/code/plain, the logs and the screenshots. The window stays off screen
# (COOOL_SELFTEST_BACKGROUND=1). One launch per scenario, each on a fresh HOME and repository (they edit the same
# files). The `rewind` scenario logs REWIND-FILES-BACK and REWIND-UNDONE and waits 4 s after each: this script reads
# the files when it sees them. Afterwards it checks git for what compare-refuse must not have made.
# One side effect outside the folder: files a rewind removes go to the Trash (NSFileManager), as for the person.
set -eu
# SHOW_HOLD=<seconds>: the window on screen (not BACKGROUND) and the run stopping that long at each shot (`hold-<s>`),
# so a picture can be taken from outside (the sandbox Mac's screen from its host).
BG=1; HOLD=""
if [ -n "${SHOW_HOLD:-}" ]; then BG=0; HOLD="hold-$SHOW_HOLD,"; fi
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${FLOW_ROOT:-/private/tmp/coool-flow-e2e}
NAME=coool-flow-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-flow-*|/tmp/coool-flow-*) ;; *) echo "FLOW_ROOT must be under /tmp/coool-flow-"; exit 1 ;; esac

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/repo"
P="$H/code/plain"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/claude" "$ROOT/bin/codex"
cp "$BIN" "$ROOT/app/$NAME"

g() { env -i HOME="$H" PATH=/usr/bin:/bin GIT_CONFIG_NOSYSTEM=1 git -C "$W" "$@"; }
# A fresh HOME, repository and plain folder.
fresh() {
  rm -rf "$H"
  mkdir -p "$W" "$P"
  g init -q -b main
  g config user.name "coool test"
  g config user.email "test@coool.invalid"
  g config commit.gpgsign false
  # A self-test keeps coool's own settings and history in its folder (.coool-*): not the person's files, so kept out
  # of checkpoints with git's exclude (checkpoints honour it as they do .gitignore).
  echo '.coool-*' >> "$W/.git/info/exclude"
  i=1; while [ $i -le 40 ]; do echo "line $i"; i=$((i + 1)); done > "$W/a.txt"
  printf 'alpha\nbeta\n' > "$W/b.txt"
  printf 'beta\ngamma\ndelta\nepsilon\n' > "$W/c.txt"
  g add -A
  g commit -q -m "start"
  printf 'not a repository\n' > "$P/readme.txt"
}

# The files as they are: a.txt's line 2, b.txt's line 2 and whether notes/new.txt exists ("line 2|beta|gone").
snap() { echo "$(sed -n 2p "$W/a.txt")|$(sed -n 2p "$W/b.txt")|$([ -e "$W/notes/new.txt" ] && echo present || echo gone)"; }
ok=1
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got [$2] want [$3]"; ok=0; fi; }

for SC in $(echo "${FLOW_SCENARIOS:-rewind,review-notes,triage,compare-refuse}" | tr ',' ' '); do
  fresh
  mkdir -p "$ROOT/shots/$SC"
  rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
  LOG="$ROOT/logs/$SC.log"
  env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
    PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin" \
    COOOL_SELFTEST="$HOLD$SC" COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots/$SC" COOOL_SELFTEST_LOG="$LOG" \
    COOOL_SELFTEST_BACKGROUND="$BG" ${SHOW_HOLD:+COOOL_SELFTEST_SIZE=1260x740} \
    "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
  APP=$!
  back=""; undone=""; touched=""; untouched=""; edited=""
  i=0
  while [ $i -lt $((300 + ${SHOW_HOLD:-0} * 20)) ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
    if ! kill -0 $APP 2>/dev/null; then echo "$SC: the app exited early (see $ROOT/logs/app.out)"; break; fi
    # The sheet is open: save b.txt (the agent's version plus a line) behind its back.
    if [ -z "$touched" ] && grep -q 'REWIND-TOUCH' "$LOG" 2>/dev/null; then cp "$W/b.txt" "$ROOT/b.agent"; echo "saved while open" >> "$W/b.txt"; touched=$(snap); fi
    # The refused Apply: nothing moved (b.txt keeps the saved line); then b.txt goes back to the agent's version.
    if [ -z "$untouched" ] && grep -q 'REWIND-UNTOUCH' "$LOG" 2>/dev/null; then untouched="$(snap)|$(tail -1 "$W/b.txt")"; cp "$ROOT/b.agent" "$W/b.txt"; fi
    if [ -z "$back" ] && grep -q 'REWIND-FILES-BACK' "$LOG" 2>/dev/null; then back=$(snap); fi
    # After the rewind, before Undo: b.txt (which the rewind put back) is edited again.
    if [ -z "$edited" ] && grep -q 'REWIND-EDIT-AFTER' "$LOG" 2>/dev/null; then printf 'alpha\nbeta edited after the rewind\n' > "$W/b.txt"; edited=$(snap); fi
    if [ -z "$undone" ] && grep -q 'REWIND-UNDONE' "$LOG" 2>/dev/null; then undone=$(snap); fi
    sleep 1
    i=$((i + 1))
  done
  kill $APP 2>/dev/null || true
  wait $APP 2>/dev/null || true
  echo "--- $SC"
  grep -E 'PASS|FAIL|WARN|SUMMARY' "$LOG" || cat "$LOG"
  grep -q 'fail=0' "$LOG" || ok=0
  if grep -q 'REWIND-FILES-BACK' "$LOG"; then
    check "rewind: b.txt saved while the sheet was open" "$touched" "line two|BETA|present"
    check "rewind: the refused Apply moved nothing (the saved line is still there)" "$untouched" "line two|BETA|present|saved while open"
    check "rewind (files only): a.txt line 2, b.txt and notes/new.txt as before the turn" "$back" "line 2|beta|gone"
    check "rewind: b.txt edited after the rewind" "$edited" "line 2|beta edited after the rewind|gone"
    check "undo rewind: the agent's files back, b.txt (edited since) left as it is" "$undone" "line two|beta edited after the rewind|present"
  fi
  if grep -q 'COMPARE-REFUSED' "$LOG"; then
    check "compare-refuse: the plain folder is as it was" "$(ls -A "$P" | tr '\n' ' ')" "readme.txt "
    check "compare-refuse: no worktree of the repository" "$(g worktree list | wc -l | tr -d ' ')" "1"
    check "compare-refuse: no branch but main" "$(g branch --format='%(refname:short)' | tr '\n' ' ')" "main "
    check "compare-refuse: nothing new next to the repositories" "$(ls -A "$H/code" | tr '\n' ' ')" "plain repo "
  fi
done
echo "shots: $ROOT/shots"
[ "${FLOW_KEEP:-0}" = 1 ] || rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
[ $ok = 1 ]
