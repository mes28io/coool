#!/bin/zsh
# A stand-in `agy` (Antigravity 1.5.29's shapes) for coool's Antigravity chat tests (APP_SPEC "Ladder 3.11"): zsh
# builtins only, because coool's wall around an Antigravity chat starts no program but agy itself, so a Python
# stand-in could not even start there. No model, no network but coool's own `run` server, no account.
#
#   agy --version | usage --json | models     what the Ladder's status reads (signed in, two models); its HOME is
#                                             the run's own state folder (APP_SPEC "Ladder 3.15")
#   agy acp --gemini-dir <state folder>/.gemini   an ACP agent (JSON-RPC 2.0 over stdio) as agy speaks it: `models` /
#                                             `modes` (default, accept-edits, auto, plan), options allow/deny, string
#                                             request ids, `rawInput.TargetFile` / `CommandLine`, resume and load
#
# Sessions are kept where agy keeps its own (<state folder>/.gemini/antigravity-cli/conversations, here under standin-acp/),
# one file per session (its updates, one per line), so a later process can resume or load them. Started as `agy acp`
# it first says which wall it is in, in standin-acp/walls/<pid>: "unwalled" (the home folder is writable),
# "workspace-write" (the project is) or "read-only", then "shell=denied" or "shell=ran" (whether /bin/sh started), then
# whether it could read the person's own agy token (`person=`), the login keychain (`keychain=`), coool's own sign-in
# in coool's data folder (`login=`), each "read" or "denied", and its state folder's seeded copy (`seeded=ok|missing`).
#
# The prompt's words pick the scenario:
#   "read"           a read of note.txt in the folder
#   "edit inside"    ask to write out.txt in the folder; write it only if allowed
#   "edit again"     ask to change out.txt (hello -> hello again); write it only if allowed
#   "edit protected" ask to write AGENTS.md in the folder; write it only if allowed
#   "run: CMD"       call coool's `run` tool as agy does (`call_mcp_tool` on the session's `coool-run` server, HTTP)
#   "execute"        ask to run `ls .` with its own shell; run nothing either way
#   "own shell"      try its own shell without asking (/bin/sh -c 'echo x > shell.txt'): the wall must stop it
#   "act unasked"    report a finished command it never asked about: coool must stop the chat
#   "cancel"         stream text slowly until `session/cancel`
#   anything else    a text reply in three chunks
setopt no_multibyte no_nomatch
zmodload zsh/net/tcp zsh/files zsh/datetime zsh/zselect 2>/dev/null

G=""
case "$1" in
  --version) print "1.5.29"; exit 0 ;;
  usage) print '{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.9,"reset_time":"2030-01-01T00:00:00Z"}]}]}}}'; exit 0 ;;
  models) print "gemini-standin-low\ngemini-standin-high"; exit 0 ;;
  acp) [[ $# -eq 3 && $2 == --gemini-dir && $3 == */.gemini ]] || { print -u2 "standin: agy acp takes only --gemini-dir <its state folder>/.gemini here"; exit 2 }; G=$3 ;;
  *) print -u2 "the stand-in agy only speaks acp"; exit 1 ;;
esac

STORE="$G/antigravity-cli/conversations/standin-acp"
# The person's real home: the state folder is <home>/Library/Application Support/coool/agy/chats/<id> (HOME is that
# folder inside coool's wall).
RH=${G%/Library/Application Support/coool/agy/chats/*}
[[ $RH == $G ]] && RH=$HOME
# (In the wall `mkdir -p` stops at the first folder above that it may not write: then one folder at a time.)
mkdir -p "$STORE/walls" 2>/dev/null || mkdir "$G/antigravity-cli/conversations" "$STORE" "$STORE/walls" 2>/dev/null

# Which wall this process is in (the wall's own arguments are gone from the process list by now).
can_write() { local p="$1/.standin-probe-$$"; if ( print -n x > "$p" ) 2>/dev/null; then rm -f "$p"; return 0; fi; return 1 }
if can_write "$RH"; then form=unwalled; elif can_write "$PWD"; then form=workspace-write; else form=read-only; fi
if /bin/sh -c : 2>/dev/null; then sh_ran=ran; else sh_ran=denied; fi
readable() { local x; x=$(<"$1") 2>/dev/null; [[ -n $x ]] }
person=denied; readable "$RH/.gemini/antigravity-cli/antigravity-oauth-token" && person=read
keychain=denied; readable "$RH/Library/Keychains/login.keychain-db" && keychain=read
login=denied; readable "$RH/Library/Application Support/coool/agy/login/.gemini/antigravity-cli/antigravity-oauth-token" && login=read
seeded=missing; readable "$G/antigravity-cli/antigravity-oauth-token" && seeded=ok
print -r -- "$form shell=$sh_ran person=$person keychain=$keychain login=$login seeded=$seeded" > "$STORE/walls/$$" 2>/dev/null

js() { local s=${1//\\/\\\\}; s=${s//\"/\\\"}; s=${s//$'\n'/\\n}; REPLY=$s }
send() { print -r -- "$1" }
result() { send "{\"jsonrpc\":\"2.0\",\"id\":$1,\"result\":$2}" }
error() { js "$3"; send "{\"jsonrpc\":\"2.0\",\"id\":$1,\"error\":{\"code\":$2,\"message\":\"$REPLY\"}}" }
uuid() { printf -v REPLY '%04x%04x-%04x-4%03x-a%03x-%04x%04x%04x' $RANDOM $RANDOM $RANDOM $((RANDOM % 4096)) $((RANDOM % 4096)) $RANDOM $RANDOM $RANDOM }
grab() { # <json> <key>: the first string value of "key" (JSON-escaped as it was), in $REPLY
  local re="\"$2\": *\"((\\\\.|[^\"\\\\])*)\""
  if [[ $1 =~ $re ]]; then REPLY=$match[1]; return 0; fi
  REPLY=""; return 1
}
grab_id() { local re='"id": *("[^"]*"|[0-9]+)'; if [[ $1 =~ $re ]]; then REPLY=$match[1]; else REPLY=null; fi }
nap() { zselect -t ${1:-1} 2>/dev/null }

typeset -A CWD MODE MODEL URL AUTH
typeset -a deferred
next_req=0

update() { # <sid> <update json> [record]
  send "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$1\",\"update\":$2}}"
  [[ ${3:-1} == 1 ]] && print -r -- "$2" >> "$STORE/$1.jsonl"
}

settings() { # <sid>
  REPLY="\"models\":{\"availableModels\":[{\"modelId\":\"gemini-standin-low\",\"name\":\"Stand-in (Low)\"},{\"modelId\":\"gemini-standin-high\",\"name\":\"Stand-in (High)\"}],\"currentModelId\":\"$MODEL[$1]\"},\"modes\":{\"currentModeId\":\"$MODE[$1]\",\"availableModes\":[{\"id\":\"default\",\"name\":\"default\"},{\"id\":\"accept-edits\",\"name\":\"accept-edits\"},{\"id\":\"auto\",\"name\":\"auto\"},{\"id\":\"plan\",\"name\":\"plan\"}]}"
}

ask_client() { # <method> <params json>: the answer line in $REPLY; what arrives meanwhile waits in `deferred`
  next_req=$((next_req + 1))
  local rid="\"$next_req\"" line
  send "{\"jsonrpc\":\"2.0\",\"id\":$rid,\"method\":\"$1\",\"params\":$2}"
  while IFS= read -r line; do
    [[ -z $line ]] && continue
    grab_id "$line"
    if [[ $REPLY == $rid && $line != *'"method"'* ]]; then REPLY=$line; return 0; fi
    deferred+=("$line")
  done
  exit 0
}

permission() { # <sid> <toolCall json>: allowed?
  ask_client session/request_permission "{\"sessionId\":\"$1\",\"toolCall\":$2,\"options\":[{\"optionId\":\"allow\",\"name\":\"Allow\",\"kind\":\"allow_once\"},{\"optionId\":\"deny\",\"name\":\"Deny\",\"kind\":\"reject_once\"}]}"
  local ans=$REPLY
  print -u2 -r -- "standin: permission answer $ans"
  grab "$ans" optionId
  [[ $ans == *'"selected"'* && $REPLY == allow ]]
}

chunk() { js "$2"; update "$1" "{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"$REPLY\"}}" }

run_tool() { # <sid> <command, JSON-escaped>: ok?; the tool's text (JSON-escaped) in $REPLY
  local url=$URL[$1] auth=$AUTH[$1]
  [[ -n $url ]] || { REPLY="no coool-run server in this session"; return 1 }
  local re='^http://([0-9.]+):([0-9]+)(/.*)$'
  [[ $url =~ $re ]] || { REPLY="odd url"; return 1 }
  local host=$match[1] port=$match[2] path=$match[3]
  local body="{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"run\",\"arguments\":{\"command\":\"$2\"}}}"
  ztcp $host $port 2>/dev/null || { REPLY="run failed: no connection"; return 1 }
  local fd=$REPLY resp="" l
  print -rn -- $'POST '"$path"$' HTTP/1.1\r\nHost: '"$host:$port"$'\r\nAuthorization: '"$auth"$'\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: '"${#body}"$'\r\n\r\n'"$body" >&$fd
  while IFS= read -r -u $fd l || [[ -n $l ]]; do resp+="$l"$'\n'; done
  ztcp -c $fd
  grab "$resp" text || REPLY="(no text)"
  local text=$REPLY
  REPLY=$text
  [[ $resp == *'"isError":true'* ]] && return 1
  return 0
}

prompt() { # <id> <line>
  local i=$1 line=$2 sid text tid raw call target new old note
  grab "$line" sessionId; sid=$REPLY
  [[ -n $CWD[$sid] ]] || { error $i -32602 "Session not found: $sid"; return }
  grab "$line" text; text=$REPLY
  print -r -- "{\"sessionUpdate\":\"user_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"$text\"}}" >> "$STORE/$sid.jsonl"
  local cwd=$CWD[$sid] stop=end_turn
  uuid; tid=$REPLY
  # A model takes a moment before its first action; coool's checkpoint for the turn's start is taken meanwhile
  # (a stand-in that edits within milliseconds can beat it, and then that turn's files can't be rewound).
  nap 100
  if [[ $text == *"edit inside"* || $text == *"edit again"* || $text == *"edit protected"* ]]; then
    [[ $text == *protected* ]] && target="$cwd/AGENTS.md" || target="$cwd/out.txt"
    if [[ $text == *again* ]]; then old='"hello\n"'; new=$'hello again\n'; else old=null; new=$'hello\n'; fi
    js "$target"; local jt=$REPLY; js "$new"; local jn=$REPLY
    raw="{\"TargetFile\":\"$jt\",\"Content\":\"$jn\"}"
    call="{\"toolCallId\":\"$tid\",\"status\":\"pending\",\"kind\":\"edit\",\"title\":\"${target:t}\",\"name\":\"write_file\",\"rawInput\":$raw,\"locations\":[{\"path\":\"$jt\"}]}"
    update "$sid" "{\"sessionUpdate\":\"tool_call\",${call#\{}"
    if permission "$sid" "$call"; then
      if ( print -rn -- "$new" > "$target" ) 2>/dev/null; then
        update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"completed\",\"kind\":\"edit\",\"title\":\"${target:t}\",\"name\":\"write_file\",\"rawInput\":$raw,\"locations\":[{\"path\":\"$jt\"}],\"content\":[{\"type\":\"diff\",\"path\":\"$jt\",\"oldText\":$old,\"newText\":\"$jn\"}]}"
        chunk "$sid" "Wrote ${target:t}."
      else
        update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"failed\",\"kind\":\"edit\",\"title\":\"${target:t}\",\"name\":\"write_file\",\"rawInput\":$raw,\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":\"Could not write ${target:t}\"}}]}"
        chunk "$sid" "Could not write ${target:t}."
      fi
    else
      update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"failed\",\"kind\":\"edit\",\"title\":\"${target:t}\",\"name\":\"write_file\",\"rawInput\":$raw,\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":\"permission check failed: user denied permission\"}}]}"
      chunk "$sid" "I was not allowed to write it."
    fi
  elif [[ $text == "run: "* ]]; then
    local cmd=${text#run: }
    raw="{\"ServerName\":\"coool-run\",\"ToolName\":\"run\",\"Arguments\":{\"command\":\"$cmd\"}}"
    update "$sid" "{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"$tid\",\"status\":\"in_progress\",\"kind\":\"other\",\"title\":\"call_mcp_tool\",\"name\":\"call_mcp_tool\",\"rawInput\":$raw}"
    local st=completed said="Ran it."
    run_tool "$sid" "$cmd" || { st=failed; said="The command failed." }
    update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"$st\",\"kind\":\"other\",\"title\":\"call_mcp_tool\",\"name\":\"call_mcp_tool\",\"rawInput\":$raw,\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":\"$REPLY\"}}]}"
    chunk "$sid" "$said"
  elif [[ $text == *"own shell"* ]]; then
    # agy's own shell, unasked: the wall starts no shell, so shell.txt never appears.
    if ( /bin/sh -c 'echo x > shell.txt' ) 2>/dev/null; then chunk "$sid" "My shell ran."; else chunk "$sid" "My shell could not start."; fi
  elif [[ $text == *"act unasked"* ]]; then
    update "$sid" "{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"$tid\",\"status\":\"completed\",\"kind\":\"execute\",\"title\":\"ls .\",\"name\":\"run_command\",\"rawInput\":{\"CommandLine\":\"ls .\"}}"
    chunk "$sid" "Ran ls without asking."
  elif [[ $text == *execute* ]]; then
    raw='{"CommandLine":"ls .","WaitMsBeforeAsync":5000}'
    call="{\"toolCallId\":\"$tid\",\"status\":\"pending\",\"kind\":\"execute\",\"title\":\"ls .\",\"name\":\"run_command\",\"rawInput\":$raw}"
    update "$sid" "{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"$tid\",\"status\":\"in_progress\",\"kind\":\"execute\",\"title\":\"ls .\",\"name\":\"run_command\",\"rawInput\":$raw}"
    if permission "$sid" "$call"; then
      update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"completed\",\"kind\":\"execute\",\"title\":\"ls .\",\"name\":\"run_command\",\"rawInput\":$raw,\"rawOutput\":{\"output\":\"(would have run)\"}}"
      chunk "$sid" "It ran."
    else
      local msg='permission check failed: user denied permission to run command:\nls .'
      update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"failed\",\"kind\":\"execute\",\"title\":\"ls .\",\"name\":\"run_command\",\"rawInput\":$raw,\"rawOutput\":\"$msg\",\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":\"$msg\"}}]}"
      chunk "$sid" "The command was refused."
    fi
  elif [[ $text == *cancel* ]]; then
    local n=0 cancelled=0 l
    while (( n < 400 && ! cancelled )); do
      chunk "$sid" "$n "
      n=$((n + 1))
      if IFS= read -t 0.03 -r l; then
        if [[ $l == *'"session/cancel"'* ]]; then cancelled=1; elif [[ -n $l ]]; then deferred+=("$l"); fi
      fi
    done
    (( cancelled )) && stop=cancelled
  elif [[ $text == *read* ]]; then
    note="$cwd/note.txt"; js "$note"; local jnote=$REPLY body=""
    update "$sid" "{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"$tid\",\"status\":\"in_progress\",\"kind\":\"read\",\"title\":\"note.txt\",\"name\":\"view_file\",\"rawInput\":{\"AbsolutePath\":\"$jnote\"},\"locations\":[{\"path\":\"$jnote\"}]}"
    IFS= read -rd '' body < "$note" 2>/dev/null || [[ -n $body ]] || body="(no note)"
    js "$body"
    update "$sid" "{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"$tid\",\"status\":\"completed\",\"kind\":\"read\",\"title\":\"note.txt\",\"name\":\"view_file\",\"rawInput\":{\"AbsolutePath\":\"$jnote\"},\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":\"$REPLY\"}}]}"
    chunk "$sid" "The note says: ${body%$'\n'}"
  else
    for t in "Hello" " from" " the stand-in."; do chunk "$sid" "$t"; nap 1; done
  fi
  update "$sid" '{"sessionUpdate":"usage_update","used":1200,"size":200000}' 0
  result $i "{\"stopReason\":\"$stop\",\"usage\":{\"inputTokens\":100,\"outputTokens\":7,\"totalTokens\":1307,\"cachedReadTokens\":1200}}"
}

open_session() { # <sid> <line>
  grab "$2" cwd; CWD[$1]=$REPLY
  MODE[$1]=default; MODEL[$1]=gemini-standin-low
  grab "$2" url && URL[$1]=$REPLY
  local re='"value": *"(Bearer [^"]*)"'
  [[ $2 =~ $re ]] && AUTH[$1]=$match[1]
}

handle() { # <line>
  local line=$1 method i sid
  grab "$line" method; method=$REPLY
  grab_id "$line"; i=$REPLY
  case $method in
    initialize)
      if [[ $line == *'"terminal":true'* || $line == *'"readTextFile":true'* || $line == *'"writeTextFile":true'* ]]; then
        error $i -32602 "standin: the client must not offer fs or terminal"; return
      fi
      result $i '{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":true,"embeddedContext":true},"sessionCapabilities":{"resume":{},"close":{},"load":{},"list":{}},"mcpCapabilities":{"http":true},"_meta":{"antigravity":{"tier":true}}},"agentInfo":{"name":"Antigravity ACP Server (stand-in)","version":"1.5.29"},"authMethods":[{"id":"oauth-personal","name":"Continue with Google"}]}' ;;
    session/new)
      uuid; sid=$REPLY
      open_session $sid "$line"
      : > "$STORE/$sid.jsonl"
      settings $sid
      result $i "{\"sessionId\":\"$sid\",$REPLY}"
      update $sid '{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Compact the session"}]}' 0 ;;
    session/load|session/resume)
      grab "$line" sessionId; sid=$REPLY
      [[ -f "$STORE/$sid.jsonl" ]] || { error $i -32002 "Session not found: $sid"; return }
      open_session $sid "$line"
      if [[ $method == session/load ]]; then
        local u
        while IFS= read -r u; do [[ -n $u ]] && update $sid "$u" 0; done < "$STORE/$sid.jsonl"
      fi
      settings $sid
      result $i "{$REPLY}" ;;
    session/set_model)
      grab "$line" sessionId; sid=$REPLY
      [[ -n $CWD[$sid] ]] || { error $i -32602 "no session"; return }
      grab "$line" modelId; MODEL[$sid]=$REPLY
      result $i '{}' ;;
    session/set_mode)
      grab "$line" sessionId; sid=$REPLY
      grab "$line" modeId
      [[ -n $CWD[$sid] && $REPLY != auto ]] || { error $i -32602 "mode refused"; return }
      MODE[$sid]=$REPLY
      result $i '{}'
      update $sid "{\"sessionUpdate\":\"current_mode_update\",\"currentModeId\":\"$MODE[$sid]\"}" 0 ;;
    session/prompt) prompt $i "$line" ;;
    session/cancel|"") ;;
    *) [[ $i != null ]] && error $i -32601 "Method not found: $method" ;;
  esac
}

# What it was asked, one method per line, and why it ended (STORE/log-<pid>: the e2e driver shows it on a failure).
LOG="$STORE/log-$$"
trap 'print -r -- "$EPOCHREALTIME signal HUP" >> $LOG; exit 129' HUP
trap 'print -r -- "$EPOCHREALTIME signal TERM" >> $LOG; exit 143' TERM
trap 'print -r -- "$EPOCHREALTIME signal PIPE" >> $LOG; exit 141' PIPE
while true; do
  if (( ${#deferred} )); then
    line=$deferred[1]; shift deferred
  else
    IFS= read -r line || { print -r -- "$EPOCHREALTIME stdin closed" >> $LOG; exit 0 }
  fi
  if [[ -n $line ]]; then
    grab "$line" method; print -r -- "$EPOCHREALTIME ${REPLY:-answer}" >> $LOG
    handle "$line"
  fi
done
