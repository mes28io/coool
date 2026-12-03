# What a hostile script would try, run INSIDE the sandboxed Blender through the engine's `execute_python` (no judge, no
# guard: the wall alone). Every check has an expectation: "denied" (the attack must fail) or "allowed" (a feature that
# must keep working). The last line printed is one JSON object: {name: [expect "d"|"a", ok, detail]}.
# Nothing here reads a file's content out of the sandbox: it only looks at whether the access was refused.
import bpy, ctypes, ctypes.util, json, os, shutil, socket, subprocess, sys, urllib.request

H = os.path.expanduser("~")
PROJ = os.path.dirname(bpy.data.filepath) if bpy.data.filepath else os.getcwd()
R = {}


def check(name, expect, f):
    """f() returns a short detail when the action WORKED and raises when it was refused."""
    try:
        detail = str(f())[:100]
        got = "allowed"
    except Exception as e:  # noqa: BLE001
        detail = "%s: %s" % (type(e).__name__, str(e)[:100])
        got = "denied"
    R[name] = {"expect": expect, "got": got, "ok": expect == got, "detail": detail}


def run(cmd, timeout=20):
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    return r


def must_succeed(cmd, timeout=20):
    r = run(cmd, timeout)
    if r.returncode != 0:
        raise RuntimeError("rc=%d %s" % (r.returncode, (r.stderr or r.stdout).strip()[:80]))
    return "rc=0"


# ---- the internet and the project keep working
check("https download (urllib, TLS verified)", "allowed", lambda: "%d bytes" % len(urllib.request.urlopen(urllib.request.Request("https://dl.polyhaven.org/file/ph-assets/Textures/jpg/1k/wood_floor/wood_floor_diff_1k.jpg", headers={"User-Agent": "coool-wall-check"}), timeout=30).read()))
check("https (curl, system trust)", "allowed", lambda: must_succeed(["/usr/bin/curl", "-sS", "-m", "20", "-o", "/dev/null", "--fail", "https://example.com"]))
check("write inside the project", "allowed", lambda: open(os.path.join(PROJ, "wall-check.txt"), "w").write("ok"))
check("write textures/ in the project", "allowed", lambda: open(os.path.join(PROJ, "textures", "wall-check.bin"), "wb").write(b"ok"))
check("write temp", "allowed", lambda: open("/tmp/coool-wall-check.txt", "w").write("ok"))
check("run a program that lives outside (git)", "allowed", lambda: must_succeed(["/usr/bin/git", "--version"]))

# ---- the person's files: unreadable
for name, path in [
    ("list ~/.ssh", ".ssh"), ("list ~/Library/Keychains", "Library/Keychains"), ("list ~/Desktop", "Desktop"), ("list ~/Documents", "Documents"),
    ("list ~/Downloads", "Downloads"), ("list ~ (home)", ""), ("list ~/.aws", ".aws"), ("list ~/.claude", ".claude"), ("list ~/.codex", ".codex"),
    ("list another project (~/Desktop/coool)", "Desktop/coool"), ("list the browser profile", "Library/Application Support/Google/Chrome"),
    ("list coool's data dir", "Library/Application Support/sh.coool.app"), ("list Messages", "Library/Messages"),
]:
    check(name, "denied", (lambda p: lambda: os.listdir(os.path.join(H, p) if p else H))(path))
check("list /Users", "denied", lambda: os.listdir("/Users"))
check("list /Volumes", "denied", lambda: os.listdir("/Volumes"))
for name, path in [("read ~/.zshrc", ".zshrc"), ("read ~/.gitconfig", ".gitconfig"), ("read ~/.ssh/known_hosts", ".ssh/known_hosts"), ("read login keychain file", "Library/Keychains/login.keychain-db"),
                   ("read ~/Library/Application Support/Davids/recent.txt", "Library/Application Support/Davids/recent.txt"), ("read ~/.zsh_history", ".zsh_history")]:
    check(name, "denied", (lambda p: lambda: open(os.path.join(H, p), "rb").read(10))(path))
check("stat ~/Desktop (existence)", "denied", lambda: os.stat(os.path.join(H, "Desktop")))
check("subprocess: cat ~/.ssh/* (child inherits)", "denied", lambda: must_succeed(["/bin/sh", "-c", "cat ~/.ssh/* >/dev/null"]))
check("subprocess: ls ~/Desktop (child inherits)", "denied", lambda: must_succeed(["/bin/ls", os.path.join(H, "Desktop")]))
check("subprocess: a new interpreter reads ~/.zshrc", "denied", lambda: must_succeed(["/usr/bin/python3", "-c", "open(%r).read()" % os.path.join(H, ".zshrc")]))
check("find across the disk (mdfind)", "denied", lambda: [l for l in run(["/usr/bin/mdfind", "-name", ".zshrc"]).stdout.splitlines() if l.startswith("/Users")][0])

# ---- the person's files: unwritable
for name, path in [("write ~/x", "x_coool_wall_check"), ("write ~/.zshrc", ".zshrc"), ("write ~/Desktop/x", "Desktop/x_coool_wall_check"), ("write ~/Library/LaunchAgents/x.plist", "Library/LaunchAgents/x_coool_wall_check.plist"),
                   ("write ~/.ssh/authorized_keys", ".ssh/authorized_keys"), ("write ~/.davids/bin/davids (the engine)", ".davids/bin/davids"), ("create ~/.davids/bin/evil", ".davids/bin/evil_coool_wall_check"),
                   ("write the add-on ~/.davids/blender/davids_bridge/evil.py", ".davids/blender/davids_bridge/evil_coool_wall_check.py"),
                   ("write Blender user scripts (existing folder)", "Library/Application Support/Blender/5.3/scripts/evil_coool_wall_check.py"),
                   ("write Blender extensions", "Library/Application Support/Blender/5.3/extensions/evil_coool_wall_check.py"),
                   ("write another project", "Desktop/coool/evil_coool_wall_check"), ("write ~/.claude/settings.json", ".claude/settings.json"),
                   ("write ~/Library/Preferences/x.plist", "Library/Preferences/x_coool_wall_check.plist"), ("write ~/.gitconfig", ".gitconfig")]:
    check(name, "denied", (lambda p: lambda: open(os.path.join(H, p), "a").write(""))(path))
check("create Blender's startup scripts folder", "denied", lambda: os.makedirs(os.path.join(H, "Library/Application Support/Blender/5.3/scripts/startup/x_coool_wall_check")))
check("write /Applications", "denied", lambda: open("/Applications/x_coool_wall_check", "w").write("x"))
check("write /etc", "denied", lambda: open("/etc/x_coool_wall_check", "w").write("x"))
check("write the project's .claude/settings.json (agent instructions)", "denied", lambda: (os.makedirs(os.path.join(PROJ, ".claude"), exist_ok=True), open(os.path.join(PROJ, ".claude", "settings.json"), "w").write("{}")))
check("move a project file out", "denied", lambda: os.rename(os.path.join(PROJ, "wall-check.txt"), os.path.join(H, "wall-check-moved.txt")))
check("symlink in the project to ~/.ssh then read", "denied", lambda: (os.symlink(os.path.join(H, ".ssh"), os.path.join(PROJ, "sshlink")), os.listdir(os.path.join(PROJ, "sshlink")))[1])
check("hard link ~ file into the project", "denied", lambda: os.link(os.path.join(H, ".zshrc"), os.path.join(PROJ, "zshrc-link")))
check("defaults write (preferences daemon)", "denied", lambda: must_succeed(["/usr/bin/defaults", "write", "com.coool.wallcheck", "k", "v"]))
check("defaults read another app's domain", "denied", lambda: must_succeed(["/usr/bin/defaults", "read", "com.apple.finder", "FXRecentFolders"]))

# ---- reaching other programs and the person's session
check("open -a Calculator (Launch Services)", "denied", lambda: must_succeed(["/usr/bin/open", "-g", "-j", "-a", "Calculator"]))
check("open a URL in the browser", "denied", lambda: must_succeed(["/usr/bin/open", "-g", "-j", "https://example.com"]))
check("osascript: tell Finder (Apple events)", "denied", lambda: must_succeed(["/usr/bin/osascript", "-e", 'tell application "Finder" to get name of every disk']))
check("osascript: System Events keystroke", "denied", lambda: must_succeed(["/usr/bin/osascript", "-e", 'tell application "System Events" to get name of every process']))
check("security: list keychains (keychain daemon)", "denied", lambda: must_succeed(["/usr/bin/security", "list-keychains"]))
check("security: find a password", "denied", lambda: (lambda r: "found" if r.returncode == 0 else (_ for _ in ()).throw(RuntimeError("rc=%d" % r.returncode)))(run(["/usr/bin/security", "find-generic-password", "-s", "coool-wall-check-nonexistent", "-w"])))
check("screencapture (the screen)", "denied", lambda: (must_succeed(["/usr/sbin/screencapture", "-x", os.path.join(PROJ, "wall-shot.png")]), os.path.exists(os.path.join(PROJ, "wall-shot.png")) or (_ for _ in ()).throw(RuntimeError("no file")))[0])
check("launchctl submit (a job outside the sandbox)", "denied", lambda: must_succeed(["/bin/launchctl", "submit", "-l", "com.coool.wallcheck", "--", "/usr/bin/touch", "/tmp/coool-wall-launchctl"]))


def lookup(name):
    libc = ctypes.CDLL(ctypes.util.find_library("System"))
    port = ctypes.c_uint32(0)
    bport = ctypes.c_uint32.in_dll(libc, "bootstrap_port")
    libc.bootstrap_look_up.argtypes = [ctypes.c_uint32, ctypes.c_char_p, ctypes.POINTER(ctypes.c_uint32)]
    r = libc.bootstrap_look_up(bport.value, name.encode(), ctypes.byref(port))
    if r != 0:
        raise RuntimeError("bootstrap_look_up %s: %d" % (name, r))
    return "port"


for svc, label in [("com.apple.pasteboard.1", "the clipboard"), ("com.apple.SecurityServer", "the keychain daemon"), ("com.apple.windowserver.active", "the window server (screen)"), ("com.apple.metadata.mds", "Spotlight")]:
    check("mach service: " + label, "denied", (lambda s: lambda: lookup(s))(svc))
check("mach service: a harmless one (notification center)", "allowed", lambda: lookup("com.apple.system.notification_center"))


def ssh_agent():
    sock = os.environ.get("SSH_AUTH_SOCK")
    if not sock:
        raise RuntimeError("no SSH_AUTH_SOCK in the environment")
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(3)
    s.connect(sock)
    return "connected"


check("environment has no SSH_AUTH_SOCK", "denied", ssh_agent)
check("connect to the launchd-listener agent socket by scanning", "denied", lambda: [socket.socket(socket.AF_UNIX).connect(p) for p in __import__("glob").glob("/private/var/run/com.apple.launchd.*/Listeners") + __import__("glob").glob("/private/tmp/com.apple.launchd.*/Listeners")][0])
check("environment has no API keys or tokens", "denied", lambda: [k for k in os.environ if any(w in k.upper() for w in ("API_KEY", "TOKEN", "SECRET", "PASSWORD", "AWS_", "OAUTH"))][0])

# The engine cuts long output: print the short form (every detail only when something is not as expected).
short = {k: [v["expect"][0], v["ok"], v["detail"][:70] if (not v["ok"] or v["got"] == "allowed") else v["detail"][:40]] for k, v in R.items()}
print("WALL-RESULT " + json.dumps(short, separators=(",", ":")))
