#!/bin/sh
# A fake `gh` for the `ship` self-test (ship-fixture.sh copies it to $ROOT/bin/gh with @ROOT@ filled in). It never
# touches the network. Every call is appended to @ROOT@/gh-calls.log as one tab-separated line: CALL, the working
# directory, then each argument. `gh pr create` keeps its body file at @ROOT@/gh-pr-1-body.md and its head, base, title
# and draft flag in @ROOT@/gh-pr-state (4 lines), which `pr list --head=` and `pr view 1` then answer from.
ROOT='@ROOT@'
# One write per call (coool runs several gh at once; pieces written apart would interleave in the log).
line=$(printf 'CALL\t%s' "$PWD"; for a in "$@"; do printf '\t%s' "$a"; done)
printf '%s\n' "$line" >> "$ROOT/gh-calls.log"
STATE="$ROOT/gh-pr-state"
URL="https://github.com/coool-test/repo/pull/1"
case "$1" in
  --version)
    echo "gh version 2.0.0 (fake)"; exit 0 ;;
  auth)
    if [ "$2" = status ]; then
      echo "github.com"
      echo "  Logged in to github.com account coool-test (fake)"
      exit 0
    fi
    exit 0 ;;
  pr)
    case "$2" in
      list)
        head=""
        for a in "$@"; do case "$a" in --head=*) head=${a#--head=} ;; esac; done
        if [ -f "$STATE" ] && [ "$(sed -n 1p "$STATE")" = "$head" ]; then printf '[{"number":1,"headRefName":"%s","headRepositoryOwner":{"login":"coool-test"}}]\n' "$head"; else echo '[]'; fi
        exit 0 ;;
      view)
        [ -f "$STATE" ] || { echo "no pull requests found" >&2; exit 1; }
        head=$(sed -n 1p "$STATE"); base=$(sed -n 2p "$STATE"); title=$(sed -n 3p "$STATE"); draft=$(sed -n 4p "$STATE")
        esc=$(printf '%s' "$title" | sed 's/\\/\\\\/g; s/"/\\"/g')
        printf '{"number":1,"url":"%s","state":"OPEN","isDraft":%s,"title":"%s","headRefName":"%s","baseRefName":"%s","mergeable":"MERGEABLE","statusCheckRollup":[],"reviews":[],"comments":[]}\n' "$URL" "$draft" "$esc" "$head" "$base"
        exit 0 ;;
      create)
        head=""; base=""; title=""; body=""; draft=false
        for a in "$@"; do
          case "$a" in
            --head=*) head=${a#--head=} ;;
            --base=*) base=${a#--base=} ;;
            --title=*) title=${a#--title=} ;;
            --body-file=*) body=${a#--body-file=} ;;
            --draft) draft=true ;;
          esac
        done
        if [ -n "$body" ] && [ -f "$body" ]; then cp "$body" "$ROOT/gh-pr-1-body.md"; fi
        printf '%s\n%s\n%s\n%s\n' "$head" "$base" "$title" "$draft" > "$STATE"
        echo "$URL"
        exit 0 ;;
    esac ;;
esac
printf 'UNSUPPORTED\t%s\n' "$*" >> "$ROOT/gh-calls.log"
echo "fake gh: not supported: $*" >&2
exit 1
