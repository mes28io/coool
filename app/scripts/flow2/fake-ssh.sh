#!/bin/sh
# A fake `ssh` for the `ship` self-test (ship-fixture.sh copies it to $ROOT/bin/fake-ssh with @ROOT@ filled in; the
# launch's GIT_SSH_COMMAND and the repository's core.sshCommand both name it). git runs it as
#   fake-ssh [options] git@github.com "git-receive-pack 'coool-test/repo.git'"
# and it serves exactly that repository from the local bare one ($ROOT/remote/repo.git); anything else is refused. It
# never opens a connection. Each call is logged to @ROOT@/ssh-calls.log.
ROOT='@ROOT@'
last=""
for a in "$@"; do last=$a; done
printf 'SSH\t%s\n' "$*" >> "$ROOT/ssh-calls.log"
case "$last" in
  "git-receive-pack 'coool-test/repo.git'" | "git-upload-pack 'coool-test/repo.git'" | "git-receive-pack '/coool-test/repo.git'" | "git-upload-pack '/coool-test/repo.git'")
    verb=${last%% *}
    exec git "${verb#git-}" "$ROOT/remote/repo.git" ;;
esac
printf 'refused\t%s\n' "$*" >> "$ROOT/ssh-calls.log"
echo "fake ssh: refused: $*" >&2
exit 128
