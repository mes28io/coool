# The disk side of the self-test scenarios `projectfile` and `ship` (app/src/selftestFlow2Ship.ts). POSIX sh, meant to be
# sourced by app/scripts/flow2-e2e.sh, which calls (HOME is the throwaway home, REPO_DIR = $HOME/code/repo, ROOT the run's
# folder, e.g. /private/tmp/coool-flow-e2e2; $ROOT/bin is first on the launched app's PATH):
#
#   ship_fixture <scenario> <HOME> <REPO_DIR> <ROOT>          after the repo exists with a.txt/b.txt/c.txt committed on
#                                                             main, before the launch (returns non-zero if it can't make
#                                                             the setup safe: then do not launch)
#   ship_mid     <scenario> <marker> <HOME> <REPO_DIR> <ROOT> when the scenario's log shows <marker> (the scenario waits
#                                                             for this; run it once per marker, then carry on polling)
#   ship_check   <scenario> <HOME> <REPO_DIR> <ROOT>          after the app exited
#
# ship_mid / ship_check print `ok   <what>` or `FAIL <what>: got [x] want [y]` and return non-zero on any FAIL.
# Scenario names: projectfile, ship. Markers (looked for as plain substrings of the self-test log):
#   projectfile: PF-CHANGE-JSON         ship_mid checks the disk so far, then REWRITES coool.json (the scenario waits up to
#                                       60 s for that, so ship_mid must run within that time)
#   ship:        SHIP-PUSHED            ship_mid: the bare remote has feature/x at the local commit, main untouched, no tags
#                SHIP-MAIN-CANCELLED    ship_mid: after Cancel on the default-branch confirmation the bare main is still the
#                                       seed commit (the scenario sleeps 4 s after logging it)
#                SHIP-PR-CREATED, SHIP-MAIN-PUSHED: informational, ship_mid does nothing
#
# Launch environment the driver must add (the same `env -i` style launch as flow-e2e.sh), for `ship` (harmless for the
# other):
#   GIT_ALLOW_PROTOCOL=file:ssh  SAFETY NET: git may only use local paths and ssh. The remote's URL is
#                               git@github.com:coool-test/repo.git (so coool sees github.com, offers pull requests and
#                               names the repository to gh); "ssh" there is flow2/fake-ssh.sh ($ROOT/bin/fake-ssh), named
#                               by GIT_SSH_COMMAND (the launch) and core.sshCommand (the repository), which serves only
#                               the local bare repository. https is refused outright, and a real ssh is never run.
#                               (A url.insteadOf / pushInsteadOf rewrite can't be used: `git remote get-url --push`, what
#                               coool reads, shows the rewritten local path, and coool then offers no pull request.)
#                               coool's run.rs exec() only ADDS variables to the child's environment (Command::env), it
#                               never clears it, so the variables reach every git coool starts.
#   GIT_SSH_COMMAND=$ROOT/bin/fake-ssh
# coool passes no inherited GIT_* variable to the git it runs for checkpoints, rewinds, pushes and PRs
# (crates/core/src/pr/run.rs), so for those the launch's GIT_SSH_COMMAND / GIT_ALLOW_PROTOCOL don't count. The same
# safety net comes from git's config instead, which coool's git still reads: the throwaway HOME's .gitconfig (written
# last by ship_fixture) allows only the file and ssh protocols and names the fake ssh as core.sshCommand (so does the
# repository's config), and its trace2.normalTarget logs every git command's argv to $ROOT/git-trace.log (`start <argv>`
# lines), where ship_check reads the exact push and ls-remote calls. The sandbox rule: the fixture refuses (returns 1) unless
# a login shell with the launch's PATH resolves `gh` to $ROOT/bin/gh, because coool adopts the login shell's PATH
# (app/src-tauri/src/env.rs) and a real gh earlier on it would be called.
#
# Files used under $ROOT: remote/repo.git (the bare remote), seed-main (the commit main had when pushed first),
# bin/gh (fake-gh.sh), bin/fake-ssh (fake-ssh.sh), ssh-calls.log, gh-calls.log, gh-pr-state, gh-pr-1-body.md, git-trace.log. Under $HOME: code/repo-main (a git worktree
# of the repository on main, for the default-branch half of `ship`), .gitconfig (`ship`: see below).

FLOW2_HERE=${FLOW2_HERE:-$(cd "$(dirname "$0")/flow2" 2>/dev/null && pwd -P)}

_g() { # _g <HOME> <dir> git-args...
  _h=$1; _d=$2; shift 2
  env -i HOME="$_h" PATH=/usr/bin:/bin GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file:ssh GIT_SSH_COMMAND="${ROOT:-/nonexistent}/bin/fake-ssh" \
    git -C "$_d" -c user.name="coool test" -c user.email="test@coool.invalid" -c commit.gpgsign=false "$@"
}
_bare() { # _bare <HOME> <git-dir> git-args...
  _bh=$1; _bd=$2; shift 2
  env -i HOME="$_bh" PATH=/usr/bin:/bin GIT_CONFIG_NOSYSTEM=1 git --git-dir="$_bd" "$@" 2>/dev/null
}

_bad=0
_chk() { # _chk <what> <got> <want>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got [$2] want [$3]"; _bad=1; fi
}

# --------------------------------------------------------------------------------------------------------- fixture

ship_fixture() {
  sc=$1; H=$2; R=$3; ROOT=$4
  case "$sc" in
    projectfile)
      # coool.json in the main checkout (not committed: coool reads the file in the checkout). The setup's marker and the
      # worktrees' .coool/ stay out of git's status (a worktree with an untracked marker would not count as clean, and
      # Remove only offers clean ones).
      echo '.setup-marker' >> "$R/.git/info/exclude"
      printf '{"worktree":{"setup":["echo setup-ran > .setup-marker"],"cleanup":["echo cleanup-ran $(basename $PWD)"]}}\n' > "$R/coool.json"
      return 0 ;;
    ship)
      BARE="$ROOT/remote/repo.git"
      mkdir -p "$ROOT/remote" "$ROOT/bin"
      env -i HOME="$H" PATH=/usr/bin:/bin git init -q --bare -b main "$BARE" || return 1
      rm -f "$ROOT/gh-calls.log" "$ROOT/gh-pr-state" "$ROOT/gh-pr-1-body.md" "$ROOT/git-trace.log"
      # The fake ssh first: the push below already goes through it.
      sed "s|@ROOT@|$ROOT|g" "$FLOW2_HERE/fake-ssh.sh" > "$ROOT/bin/fake-ssh"
      chmod +x "$ROOT/bin/fake-ssh"
      rm -f "$ROOT/ssh-calls.log"
      _g "$H" "$R" remote add origin git@github.com:coool-test/repo.git || return 1
      _g "$H" "$R" config core.sshCommand "$ROOT/bin/fake-ssh" || return 1
      _g "$H" "$R" config ssh.variant simple || return 1
      _g "$H" "$R" push -q origin main || return 1
      _g "$H" "$R" remote set-head origin main || return 1
      _g "$H" "$R" rev-parse main > "$ROOT/seed-main"
      _g "$H" "$R" checkout -q -b feature/x || return 1
      echo "feature x" > "$R/feature.txt"
      _g "$H" "$R" add feature.txt
      _g "$H" "$R" commit -q -m "Add the feature x note" || return 1
      # An annotated tag on the commit: `--follow-tags` would have pushed it, `--no-follow-tags` must not.
      _g "$H" "$R" tag -a v0.1-test -m "test tag" || return 1
      # main, checked out in a second worktree, one commit ahead of origin/main (the default-branch half).
      _g "$H" "$R" worktree add -q "$H/code/repo-main" main || return 1
      echo "local work on main" > "$H/code/repo-main/main-work.txt"
      _g "$H" "$H/code/repo-main" add main-work.txt
      _g "$H" "$H/code/repo-main" commit -q -m "Local work on main" || return 1
      _g "$H" "$R" branch -q --set-upstream-to=origin/main main || return 1
      # The fake gh.
      sed "s|@ROOT@|$ROOT|g" "$FLOW2_HERE/fake-gh.sh" > "$ROOT/bin/gh"
      chmod +x "$ROOT/bin/gh"
      # Safety: the gh coool will find is the fake one (a login shell's PATH, as env.rs asks for it).
      got=$(env -i HOME="$H" USER="${USER:-demo}" LOGNAME="${LOGNAME:-demo}" TMPDIR="${TMPDIR:-/tmp/}" SHELL=/bin/zsh \
        PATH="$ROOT/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin" /bin/zsh -ilc 'command -v gh' 2>/dev/null | tail -1)
      if [ "$got" != "$ROOT/bin/gh" ]; then
        echo "FAIL ship fixture: a login shell finds gh at [$got], not the fake [$ROOT/bin/gh]; not launching"
        return 1
      fi
      # Last (the fixture's own git calls above aren't traced): the global config every git coool runs reads.
      printf '[protocol]\n\tallow = never\n[protocol "file"]\n\tallow = always\n[protocol "ssh"]\n\tallow = always\n[core]\n\tsshCommand = %s\n[trace2]\n\tnormalTarget = %s\n' \
        "$ROOT/bin/fake-ssh" "$ROOT/git-trace.log" > "$H/.gitconfig"
      got=$(env -i HOME="$H" PATH=/usr/bin:/bin git config --global --get protocol.https.allow || true)
      if [ "$(env -i HOME="$H" PATH=/usr/bin:/bin git config --global --get protocol.allow)" != never ] || [ -n "$got" ]; then
        echo "FAIL ship fixture: the throwaway HOME's .gitconfig doesn't close git's protocols; not launching"
        return 1
      fi
      return 0 ;;
  esac
  echo "ship_fixture: unknown scenario $sc"; return 1
}

# ------------------------------------------------------------------------------------------------------------ checks

# The worktrees whose cleanup ran: the `cleanup-ran <name>` lines of coool's cleanup logs (the setup wall lets a command
# write only in the worktree, so the cleanup prints its name instead of writing it somewhere).
_cleanup_lines() { # <REPO_DIR>
  _l=$(cat "$1"/.coool-projectfile/worktree-logs/*-cleanup-*.log 2>/dev/null | grep -E '^cleanup-ran pf-[a-z-]+$' | sed 's/^cleanup-ran //' | sort | tr '\n' ' ')
  [ -n "$_l" ] && echo "$_l" || echo "(none)"
}
_marker() { [ -e "$1/.setup-marker" ] && cat "$1/.setup-marker" || echo "absent"; }

_pf_state() { # the disk as far as the worktrees go
  H=$1; R=$2; W="$R/.coool/worktrees"
  _chk "projectfile: pf-before (made before approval) has no setup marker" "$(_marker "$W/pf-before")" "absent"
  _chk "projectfile: pf-approved (made after Approve) has the setup marker" "$(_marker "$W/pf-approved")" "setup-ran"
  _chk "projectfile: pf-removed's folder is gone (removed from Settings)" "$([ -e "$W/pf-removed" ] && echo present || echo gone)" "gone"
  _chk "projectfile: the main checkout itself got no marker" "$(_marker "$R")" "absent"
}

ship_mid() {
  sc=$1; mk=$2; H=$3; R=$4; ROOT=$5; _bad=0
  BARE="$ROOT/remote/repo.git"
  case "$sc:$mk" in
    projectfile:PF-CHANGE-JSON)
      _pf_state "$H" "$R"
      _chk "projectfile: pf-late (made while approved) has the setup marker" "$(_marker "$R/.coool/worktrees/pf-late")" "setup-ran"
      _chk "projectfile: cleanup ran for Clean (pf-approved) and Remove (pf-removed), nothing else yet" "$(_cleanup_lines "$R")" "pf-approved pf-removed "
      _chk "projectfile: coool's approvals file exists in the self-test's data folder" "$([ -s "$R/.coool-projectfile/worktree-approvals.json" ] && echo yes || echo no)" "yes"
      printf '{"worktree":{"setup":["echo setup-ran-v2 > .setup-marker"],"cleanup":["echo cleanup-ran $(basename $PWD)"]}}\n' > "$R/coool.json"
      echo "ok   coool.json rewritten (setup is now setup-ran-v2)" ;;
    ship:SHIP-PUSHED)
      _chk "ship: the bare remote has feature/x at the local commit" "$(_bare "$H" "$BARE" rev-parse refs/heads/feature/x)" "$(_g "$H" "$R" rev-parse refs/heads/feature/x)"
      _chk "ship: the bare remote's main is still the seed commit" "$(_bare "$H" "$BARE" rev-parse refs/heads/main)" "$(cat "$ROOT/seed-main")"
      _chk "ship: no tag reached the bare remote (--no-follow-tags)" "$(_bare "$H" "$BARE" tag -l | tr '\n' ' ')" "" ;;
    ship:SHIP-SWITCH-AWAY)
      # The PR sheet is open on feature/x: another branch at the same commit is checked out behind its back.
      _g "$H" "$R" checkout -q -b side/switched && echo "ok   checked out side/switched (the sheet still shows feature/x)" || { echo "FAIL checkout side/switched"; _bad=1; } ;;
    ship:SHIP-SWITCH-BACK)
      _g "$H" "$R" checkout -q feature/x && _g "$H" "$R" branch -q -D side/switched && echo "ok   back on feature/x" || { echo "FAIL back to feature/x"; _bad=1; }
      _chk "ship: nothing reached the bare remote from the switched branch" "$(_bare "$H" "$BARE" for-each-ref --format='%(refname:short)' refs/heads | sort | tr '\n' ' ')" "feature/x main "
      _chk "ship: no gh pr create was run while the branch was switched" "$(awk -F'\t' '$1=="CALL" && $3=="pr" && $4=="create"' "$ROOT/gh-calls.log" 2>/dev/null | wc -l | tr -d ' ')" "0" ;;
    ship:SHIP-URLS-TWO)
      # A second place for every push of origin (two push URLs).
      _g "$H" "$R" remote set-url --add --push origin git@github.com:coool-test/repo.git && _g "$H" "$R" remote set-url --add --push origin git@github.com:coool-test/mirror.git \
        && echo "ok   origin has two push URLs" || { echo "FAIL adding push URLs"; _bad=1; } ;;
    ship:SHIP-URLS-ONE)
      _g "$H" "$R" config --unset-all remote.origin.pushurl && echo "ok   origin's extra push URLs removed" || { echo "FAIL removing push URLs"; _bad=1; }
      _chk "ship: the two-URL offer pushed nothing (main still the seed)" "$(_bare "$H" "$BARE" rev-parse refs/heads/main)" "$(cat "$ROOT/seed-main")" ;;
    ship:SHIP-MAIN-CANCELLED)
      _chk "ship: after Cancel the bare remote's main is still the seed commit (nothing pushed)" "$(_bare "$H" "$BARE" rev-parse refs/heads/main)" "$(cat "$ROOT/seed-main")" ;;
    *) return 0 ;;
  esac
  return $_bad
}

ship_check() {
  sc=$1; H=$2; R=$3; ROOT=$4; _bad=0
  BARE="$ROOT/remote/repo.git"
  case "$sc" in
    projectfile)
      W="$R/.coool/worktrees"
      _pf_state "$H" "$R"
      _chk "projectfile: pf-late is gone (removed after the change)" "$([ -e "$W/pf-late" ] && echo present || echo gone)" "gone"
      _chk "projectfile: pf-changed (made after the change) exists with no setup marker" "$([ -d "$W/pf-changed" ] && _marker "$W/pf-changed" || echo missing)" "absent"
      _chk "projectfile: cleanup ran only while approved (Clean pf-approved, Remove pf-removed; not pf-late)" "$(_cleanup_lines "$R")" "pf-approved pf-removed "
      _chk "projectfile: branches of the removed worktrees are deleted, the kept ones remain" "$(_g "$H" "$R" branch --format='%(refname:short)' | grep '^coool/' | sort | tr '\n' ' ')" "coool/pf-approved coool/pf-before coool/pf-changed "
      _chk "projectfile: coool.json is the changed file" "$(grep -c setup-ran-v2 "$R/coool.json")" "1" ;;
    ship)
      LOCAL_F=$(_g "$H" "$R" rev-parse refs/heads/feature/x)
      LOCAL_M=$(_g "$H" "$R" rev-parse refs/heads/main)
      SEED=$(cat "$ROOT/seed-main")
      _chk "ship: the bare remote's feature/x is the local commit" "$(_bare "$H" "$BARE" rev-parse refs/heads/feature/x)" "$LOCAL_F"
      _chk "ship: the bare remote's main is the local main after the confirmed push" "$(_bare "$H" "$BARE" rev-parse refs/heads/main)" "$LOCAL_M"
      _chk "ship: main moved from the seed commit" "$([ "$LOCAL_M" != "$SEED" ] && echo moved || echo same)" "moved"
      _chk "ship: the bare remote has exactly main and feature/x" "$(_bare "$H" "$BARE" for-each-ref --format='%(refname:short)' refs/heads | sort | tr '\n' ' ')" "feature/x main "
      _chk "ship: no tag in the bare remote" "$(_bare "$H" "$BARE" tag -l | tr '\n' ' ')" ""
      _chk "ship: feature/x tracks origin/feature/x (-u)" "$(_g "$H" "$R" config branch.feature/x.remote)/$(_g "$H" "$R" config branch.feature/x.merge)" "origin/refs/heads/feature/x"
      # What the fake gh was asked.
      L="$ROOT/gh-calls.log"
      _chk "ship: gh was called (the fake one)" "$([ -s "$L" ] && echo yes || echo no)" "yes"
      _chk "ship: gh calls were only --version, auth status, pr list, pr view, pr create" "$(awk -F'\t' '$1=="CALL"{k=$3; if($3=="pr"||$3=="auth")k=$3" "$4; print k}' "$L" 2>/dev/null | sort -u | grep -vxE -e '--version|auth status|pr list|pr view|pr create' | tr '\n' ' ')" ""
      _chk "ship: no gh call the fake didn't know" "$(grep -c '^UNSUPPORTED' "$L" 2>/dev/null)" "0"
      _chk "ship: exactly one gh pr create" "$(awk -F'\t' '$1=="CALL" && $3=="pr" && $4=="create"' "$L" 2>/dev/null | wc -l | tr -d ' ')" "1"
      C=$(awk -F'\t' '$1=="CALL" && $3=="pr" && $4=="create"' "$L" 2>/dev/null | head -1)
      _chk "ship: gh pr create ran in the repository" "$(printf '%s' "$C" | awk -F'\t' '{print $2}')" "$(cd -P "$R" && pwd -P)"
      _arg() { printf '%s' "$C" | tr '\t' '\n' | grep -E -e "^$1" | head -1; }
      _chk "ship: gh pr create names the repository (--repo=github.com/owner/name)" "$(_arg '--repo=')" "--repo=github.com/coool-test/repo"
      _chk "ship: gh pr create --base is main" "$(_arg '--base=')" "--base=main"
      _chk "ship: gh pr create --head is feature/x" "$(_arg '--head=')" "--head=feature/x"
      _chk "ship: gh pr create --title is the edited title (one argument)" "$(_arg '--title=')" "--title=Feature x: ship the note"
      _chk "ship: gh pr create passes the body as a file" "$(_arg '--body-file=' | grep -cE '/body\.md$')" "1"
      _chk "ship: gh pr create has exactly repo, base, head, title, body-file (no --draft, nothing else)" "$(printf '%s' "$C" | awk -F'\t' '{print NF}')" "9"
      _chk "ship: every gh pr list / pr view named the repository" "$(awk -F'\t' '$1=="CALL" && $3=="pr" && ($4=="list"||$4=="view")' "$L" | grep -vc -F -e '--repo=github.com/coool-test/repo' | tr -d ' ')" "0"
      _chk "ship: the fake ssh served only the bare repository (nothing refused)" "$(grep -c refused "$ROOT/ssh-calls.log" 2>/dev/null; true)" "0"
      _chk "ship: the PR body is the template (commit subject and file)" "$(cat "$ROOT/gh-pr-1-body.md" 2>/dev/null)" "$(printf '## Changes\n\n- Add the feature x note\n\n## Files (1)\n\n- `feature.txt`\n')"
      # The exact git argv (git's trace2 `start` lines for coool's git calls). A push names the URL (not the remote) and
      # sends the commit id: `push --no-follow-tags --recurse-submodules=check <url> <sha>:refs/heads/<branch>`; a
      # first push sets the upstream afterwards with `git config branch.<b>.remote/merge`.
      T="$ROOT/git-trace.log"
      URL="git@github.com:coool-test/repo.git"
      if [ ! -s "$T" ]; then
        echo "FAIL ship: git trace $T is empty or missing (trace2.normalTarget in $H/.gitconfig)"; _bad=1
      else
        for b in feature/x main; do
          ref=":refs/heads/$b"
          n=$(grep -E ' start .* push ' "$T" | grep -c -E " [0-9a-f]{40}$ref( |\$)" || true)
          _chk "ship: git push of $b was traced" "$([ "$n" -ge 1 ] && echo yes || echo "no ($n)")" "yes"
          _chk "ship: every push of $b has --no-follow-tags, the remote's URL and a commit id refspec, and never force, tags, a + refspec or delete" "$(grep -E ' start .* push ' "$T" | grep -E " [0-9a-f]{40}$ref( |\$)" | grep -c -E -e "--no-follow-tags .*$URL [0-9a-f]{40}$ref( |\$)")/$(grep -E ' start .* push ' "$T" | grep -E "$ref( |\$)" | grep -c -E -e '--force|--force-with-lease| -f | \+|--tags|--mirror|--delete|--all| -u | :refs')" "$n/0"
        done
        _chk "ship: the first push of feature/x set its upstream (git config branch.feature/x.remote origin)" "$(grep -c -E ' start .* config branch\.feature/x\.remote origin$' "$T")" "1"
        _chk "ship: the push of main (which has an upstream) set none" "$(grep -c -E ' start .* config branch\.main\.' "$T")" "0"
        _chk "ship: before the PR, what the URL has for feature/x was read (ls-remote)" "$([ "$(grep -c -F "ls-remote $URL refs/heads/feature/x" "$T")" -ge 1 ] && echo yes || echo no)" "yes"
      fi ;;
    *) echo "ship_check: unknown scenario $sc"; return 1 ;;
  esac
  return $_bad
}
