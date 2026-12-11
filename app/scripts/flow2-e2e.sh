#!/bin/sh
# The rest of the 0.8 features end to end in the real app (app/src/selftestFlow2.ts and selftestFlow2Ship.ts), with the
# stand-in CLIs of app/scripts/readme-shots (no model, no network, no account) and real key presses:
#
#   COOOL_BIN=<debug build with the current frontend> sh app/scripts/flow2-e2e.sh
#
# FLOW2_SCENARIOS picks some (default: all, comma-separated): triage-keys, flow-keys, compare-run, carry-on, limit,
# ladder-restart, usage-refresh, projectfile, ship. One launch each, on a fresh HOME and repository under $FLOW2_ROOT
# (default /private/tmp/coool-flow2-e2e). The window is in front (key presses go to the front app) at 1280 x 760.
# When the log says `PRESS <key> [cmd] [shift]` this script posts that key as a HID event (flow2/keypost.swift: needs
# Accessibility for whatever runs this script); at the other markers it reads or changes the disk (flow2/ship-fixture.sh
# for projectfile and ship). Run it in the sandbox Mac, never on the person's own: it takes the keyboard and the front.
# `ship` never reaches a network: the remote is a local bare repository, `gh` is flow2/fake-gh.sh, and every git coool
# runs gets GIT_ALLOW_PROTOCOL=file:ssh and GIT_SSH_COMMAND=$ROOT/bin/fake-ssh through the $ROOT/bin/git wrapper
# (ship-fixture.sh; coool drops inherited GIT_* variables) and core.sshCommand (flow2/fake-ssh.sh: it serves only the
# local bare repository, so the github.com URL coool sees never leaves the machine; with no fake-ssh, ssh just fails).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
ROOT=${FLOW2_ROOT:-/private/tmp/coool-flow2-e2e}
NAME=coool-flow2-e2e
BIN=${COOOL_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/coool}
[ -x "$BIN" ] || { echo "no binary at $BIN (set COOOL_BIN)"; exit 1; }
case "$ROOT" in /private/tmp/coool-flow2-*|/tmp/coool-flow2-*) ;; *) echo "FLOW2_ROOT must be under /tmp/coool-flow2-"; exit 1 ;; esac
FLOW2_HERE="$HERE/flow2"
. "$FLOW2_HERE/ship-fixture.sh"

rm -rf "$ROOT"
H="$ROOT/home"
W="$H/code/repo"
mkdir -p "$ROOT/bin" "$ROOT/app" "$ROOT/logs" "$ROOT/tools"
cp "$HERE/readme-shots/standin-claude.py" "$ROOT/bin/claude"
cp "$HERE/readme-shots/standin-codex.py" "$ROOT/bin/codex"
chmod +x "$ROOT/bin/claude" "$ROOT/bin/codex"
cp "$BIN" "$ROOT/app/$NAME"
swiftc -O "$FLOW2_HERE/keypost.swift" -o "$ROOT/tools/keypost" 2>"$ROOT/logs/keypost-build.txt" || { echo "keypost didn't build"; cat "$ROOT/logs/keypost-build.txt"; exit 1; }

g() { env -i HOME="$H" PATH=/usr/bin:/bin GIT_CONFIG_NOSYSTEM=1 git -C "$W" "$@"; }
fresh() {
  rm -rf "$H"
  mkdir -p "$W"
  g init -q -b main
  g config user.name "coool test"
  g config user.email "test@coool.invalid"
  g config commit.gpgsign false
  echo '.coool-*' >> "$W/.git/info/exclude"
  i=1; while [ $i -le 40 ]; do echo "line $i"; i=$((i + 1)); done > "$W/a.txt"
  printf 'alpha\nbeta\n' > "$W/b.txt"
  printf 'beta\ngamma\ndelta\nepsilon\n' > "$W/c.txt"
  g add -A
  g commit -q -m "start"
}

# Stand-in `opencode` and `agy` (usage-refresh): --version's last number is the time in seconds, so a later reading
# shows a larger one (coool reads them inside its status wall, where a stand-in can keep no count of its own); signed
# in to OpenCode Go and Antigravity; nothing else they say is read. coool's lane wall finds the CLIs in the account's
# own home (getpwuid), not $HOME: they go there (~/.opencode/bin/opencode, ~/.local/bin/agy), never over a real install,
# and are removed after the scenario (unfakes, and at exit).
RH=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')
PLANTED=""
fakes() {
  for c in opencode agy; do
    cat > "$ROOT/bin/$c" <<EOF
#!/bin/sh
# coool-flow2-e2e stand-in
case "\$1" in
  --version) echo "$( [ $c = opencode ] && echo 1.4 || echo 1.5).\$(date +%s)" ;;
  auth) printf '\342\227\217 OpenCode Go oauth\n' ;;
  models) [ "$c" = opencode ] && echo "opencode-go/kimi-k3" || echo "gemini-3.5-pro" ;;
  usage) echo '{}' ;;
  stats) echo "" ;;
  *) exit 1 ;;
esac
EOF
    chmod +x "$ROOT/bin/$c"
    case $c in opencode) d=.opencode/bin ;; *) d=.local/bin ;; esac
    if [ -e "$RH/$d/$c" ] && ! grep -q 'coool-flow2-e2e stand-in' "$RH/$d/$c"; then echo "$RH/$d/$c exists and isn't the stand-in: run this in the sandbox Mac"; exit 1; fi
    [ -e "$RH/$d/$c" ] || PLANTED="$PLANTED $RH/$d/$c"
    mkdir -p "$RH/$d"
    cp "$ROOT/bin/$c" "$RH/$d/$c"
  done
}
unfakes() { for f in $PLANTED; do rm -f "$f"; done; PLANTED=""; }
trap unfakes EXIT

ok=1
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got [$2] want [$3]"; ok=0; fi; }

for SC in $(echo "${FLOW2_SCENARIOS:-triage-keys,flow-keys,compare-run,carry-on,limit,ladder-restart,usage-refresh,projectfile,ship}" | tr ',' ' '); do
  fresh
  rm -f "$ROOT/bin/opencode" "$ROOT/bin/agy" "$ROOT/bin/gh" "$ROOT/bin/fake-ssh" "$ROOT/bin/git"
  unfakes
  case "$SC" in
    carry-on|limit) touch "$H/.standin-signed-in" "$H/.standin-echo" ;;
    ladder-restart) touch "$H/.standin-args" ;;
    usage-refresh) fakes ;;
    projectfile|ship) (ship_fixture "$SC" "$H" "$W" "$ROOT") || { echo "--- $SC: the fixture refused; not launched"; ok=0; continue; } ;;
  esac
  mkdir -p "$ROOT/shots/$SC"
  rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
  LOG="$ROOT/logs/$SC.log"
  env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" LANG=en_US.UTF-8 SHELL=/bin/zsh \
    PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin" \
    COOOL_SELFTEST="$SC" COOOL_SELFTEST_DIR="$W" COOOL_SELFTEST_SHOTS="$ROOT/shots/$SC" COOOL_SELFTEST_LOG="$LOG" \
    COOOL_SELFTEST_SIZE=1280x760 GIT_ALLOW_PROTOCOL=file:ssh GIT_SSH_COMMAND="$ROOT/bin/fake-ssh" \
    "$ROOT/app/$NAME" >> "$ROOT/logs/app.out" 2>&1 &
  APP=$!
  done_presses=0; seen_marks=""
  limit=420; [ "$SC" = limit ] && limit=720
  i=0
  while [ $i -lt $((limit * 4)) ] && ! grep -q ' END$' "$LOG" 2>/dev/null; do
    if ! kill -0 $APP 2>/dev/null; then echo "$SC: the app exited early (see $ROOT/logs/app.out)"; break; fi
    # Key presses, in order, each once.
    n=$(grep -c ' PRESS ' "$LOG" 2>/dev/null || true)
    while [ "${n:-0}" -gt $done_presses ]; do
      done_presses=$((done_presses + 1))
      spec=$(grep ' PRESS ' "$LOG" | sed -n "${done_presses}p" | sed 's/.* PRESS //')
      # shellcheck disable=SC2086
      r=$("$ROOT/tools/keypost" $APP $spec 2>&1 || true)
      echo "$(date +%s) key [$spec]: $r" >> "$ROOT/logs/$SC.keys"
    done
    for mk in PF-CHANGE-JSON SHIP-PUSHED SHIP-SWITCH-AWAY SHIP-SWITCH-BACK SHIP-URLS-TWO SHIP-URLS-ONE SHIP-MAIN-CANCELLED; do
      case " $seen_marks " in *" $mk "*) continue ;; esac
      if grep -q " $mk" "$LOG" 2>/dev/null; then
        seen_marks="$seen_marks $mk"
        (ship_mid "$SC" "$mk" "$H" "$W" "$ROOT") >> "$ROOT/logs/$SC.mid" 2>&1 || true
      fi
    done
    sleep 0.25
    i=$((i + 1))
  done
  kill $APP 2>/dev/null || true
  wait $APP 2>/dev/null || true
  echo "--- $SC"
  grep -E 'PASS|FAIL|WARN|SUMMARY' "$LOG" || cat "$LOG"
  grep -q 'fail=0' "$LOG" || ok=0
  [ -f "$ROOT/logs/$SC.keys" ] && sed 's/^/     /' "$ROOT/logs/$SC.keys"
  if [ -f "$ROOT/logs/$SC.mid" ]; then cat "$ROOT/logs/$SC.mid"; grep -q '^FAIL' "$ROOT/logs/$SC.mid" && ok=0; fi
  case "$SC" in
    compare-run)
      if grep -q 'COMPARE-STARTED' "$LOG"; then
        set -- $(grep 'COMPARE-STARTED' "$LOG" | sed 's/.*COMPARE-STARTED //' | tr '|' ' ')
        check "compare-run: git lists the main checkout and two worktrees" "$(g worktree list | wc -l | tr -d ' ')" "3"
        for wt in "$1" "$2"; do
          check "compare-run: $(basename "$wt") is a worktree of the repository" "$(g worktree list --porcelain | grep -c "^worktree $wt\$")" "1"
          check "compare-run: $(basename "$wt") has the agent's edits (a.txt line 2, notes/new.txt)" "$(sed -n 2p "$wt/a.txt")|$([ -e "$wt/notes/new.txt" ] && echo present || echo gone)" "line two|present"
        done
        check "compare-run: the main checkout is untouched" "$(sed -n 2p "$W/a.txt")|$([ -e "$W/notes/new.txt" ] && echo present || echo gone)|$(g status --porcelain --untracked-files=no | wc -l | tr -d ' ')" "line 2|gone|0"
        check "compare-run: one branch per worktree besides main" "$(g branch --format='%(refname:short)' | grep -vx main | wc -l | tr -d ' ')" "2"
        echo "     branches: $(g branch --format='%(refname:short)' | tr '\n' ' ')"
      fi ;;
    carry-on)
      if grep -q 'FORK-WORKTREE' "$LOG"; then
        wt=$(grep 'FORK-WORKTREE' "$LOG" | sed 's/.*FORK-WORKTREE //')
        check "carry-on: the worktree fork's folder is a worktree of the repository" "$(g worktree list --porcelain | grep -c "^worktree $wt\$")" "1"
      fi ;;
    projectfile|ship)
      (ship_check "$SC" "$H" "$W" "$ROOT") || ok=0 ;;
  esac
done
echo "shots: $ROOT/shots"
[ "${FLOW2_KEEP:-0}" = 1 ] || rm -rf "$HOME/Library/WebKit/$NAME" "$HOME/Library/Caches/$NAME"
[ $ok = 1 ]
