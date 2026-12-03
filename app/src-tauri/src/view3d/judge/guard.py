# coool's 3D guard: the runtime layer of the 3D judge (docs/APP_SPEC.md "3D safety").
#
# Sent to Blender's Python inside every `execute_python` call (the relay wraps the agent's code, see judge.rs `wrap`),
# installed once per interpreter, entered with a policy for the length of the call and left in `finally`. It is a
# `sys.addaudithook` hook, so it sees the real action at the moment it happens, with real arguments: the resolved path
# of a file, the address a socket connects to, the program a subprocess starts. It acts only on the thread that runs the
# call (and on threads that thread starts), so the engine's own threads are never affected.
#
# Valid for Python 3.9 to 3.14, standard library only. All state lives in closures: the module exposes `run` and
# nothing else. It is a guard against an agent that was fooled, not a jail for hostile native code: Python cannot
# promise more, and judge.rs reads the code first (a reading that sends anything unusual to a model and the person).

__all__ = ["run"]


def _make():
    import json
    import os
    import sys
    import tempfile
    import threading  # noqa: F401  (imported here so the hook never has to import)
    import _thread

    get_ident = _thread.get_ident
    realpath = os.path.realpath
    sep = os.sep
    states = {}      # thread id -> the call state it is guarded by (the call's thread and what it started)
    current = [None]  # the call in progress
    snap = [frozenset()]  # thread ids alive when it started
    busy = set()     # threads inside the hook (its own work raises events too)
    flags = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND

    # Places Blender writes to by itself (found once, before any user code).
    blender_roots = []
    try:
        import bpy
        # Not SCRIPTS or EXTENSIONS: Python put there runs at Blender's next start, outside any call.
        for kind in ("CONFIG", "DATAFILES", "CACHE"):
            try:
                d = bpy.utils.user_resource(kind)
                if d:
                    blender_roots.append(d)
            except Exception:
                pass
        if getattr(bpy.app, "tempdir", None):
            blender_roots.append(bpy.app.tempdir)
    except Exception:
        pass
    temp_roots = [tempfile.gettempdir(), "/tmp", "/var/tmp"]

    def low(p):
        return p.lower()

    def real(p):
        """The resolved absolute path (lowercase: macOS volumes are case-insensitive), or None for an fd."""
        if isinstance(p, int):
            return None
        try:
            p = os.fsdecode(p)
        except Exception:
            return None
        if not p:
            p = "."
        try:
            return low(realpath(p))
        except Exception:
            return low(os.path.abspath(p))

    def inside(root, path):
        return path == root or path.startswith(root + sep)

    def shown(p, home):
        """A path as the person reads it: resolved, in its real case, `~/…` for the home folder."""
        try:
            o = realpath(os.fsdecode(p) or ".")
        except Exception:
            o = str(p)
        if home and inside(low(home), low(o)):
            return "~" + o[len(home):]
        return o

    SECRET_NAMES = (".netrc", ".npmrc", ".pgpass", ".pypirc", ".git-credentials", "credentials", "credentials.json", "id_rsa", "id_dsa",
                    "id_ecdsa", "id_ed25519", "secrets.json", "secrets.yml", "secrets.yaml", ".htpasswd", "wallet.dat")
    SECRET_SUFFIX = (".pem", ".p12", ".pfx", ".key", ".kdbx", ".keychain", ".keychain-db", ".jks", ".ovpn", ".asc")

    def is_secret(path, st):
        """Whether reading `path` (resolved, lowercase) reads a place with secrets."""
        name = path.rsplit(sep, 1)[-1]
        if name == ".env" or name.startswith(".env.") or name.endswith(".env"):
            return True
        if name in SECRET_NAMES or name.endswith(SECRET_SUFFIX):
            return True
        if name.startswith("id_") and not name.endswith(".pub"):
            return True
        for r in st["secret"]:
            if inside(r, path):
                return True
        # The engine's own token and the like, wherever Davids or Blender keep it.
        if "token" in name and ("davids" in path or "blender" in path):
            return True
        return False

    def write_ok(path, st):
        if path == "/dev/null":
            return True
        if st["write_any"]:
            return not is_secret(path, st) or read_allowed(path, st)
        for r in st["nowrite"]:
            if inside(r, path):
                return False
        top = st["wtop"]
        if top and inside(top, path):
            # In the project: never `.git` or git's instruction files, wherever (the same as the wall).
            if any(c in (".git", ".gitattributes", ".gitmodules") for c in path[len(top):].split(sep)):
                return False
        for r in st["wroots"]:
            if inside(r, path):
                return True
        if top and path.rpartition(sep)[0] == top:
            name = path.rpartition(sep)[2]
            if name in st["wfiles"] or is_blend_name(name):
                return True
        return False

    def is_blend_name(name):
        """A .blend at the top of the project or one of Blender's save companions (the same as the wall's)."""
        at = name.rfind(".blend")
        if at <= 0:
            return False
        tail = name[at + 6:]
        return tail == "" or tail == "@" or tail.isdigit()

    def is_pyc(path):
        """Python's own bytecode cache (an import tries to write it; a refusal there is silent and harmless)."""
        d, _, name = path.rpartition(sep)
        return d.endswith(sep + "__pycache__") and ".pyc" in name

    def read_allowed(path, st):
        for r in st["rroots"]:
            if inside(r, path):
                return True
        return False

    LOOPBACK_NAMES = ("localhost", "localhost.localdomain", "ip6-localhost")

    def host_of(addr):
        if isinstance(addr, tuple) and addr:
            return addr[0], (addr[1] if len(addr) > 1 else None)
        return None, None

    def loopback(host):
        if host is None or host == "":
            return True
        if isinstance(host, bytes):
            try:
                host = host.decode("ascii")
            except Exception:
                return False
        if not isinstance(host, str):
            return False
        h = host.lower().strip("[]")
        if h in LOOPBACK_NAMES:
            return True
        if h.startswith("127.") or h == "::1" or h == "::ffff:127.0.0.1":
            return all(c.isdigit() or c == "." for c in h) if h.startswith("127.") else True
        return False

    def prog_of(x):
        try:
            return os.path.basename(os.fsdecode(x)).lower()
        except Exception:
            return str(x)[:40]

    def judge(ev, a, st):
        """None to let it happen; else a (kind, what) that is blocked."""
        al = st["allow"]
        # ---- tampering and ways round the guard: never allowed
        if ev == "sys.addaudithook" or ev in ("sys.settrace", "sys.setprofile", "sys._current_frames", "sys._current_exceptions"):
            return ("code", "tamper with the guard")
        if ev.startswith("gc.get_"):
            return ("code", "look at Python's objects")
        if ev.startswith("ctypes."):
            return ("code", "load native code (ctypes)")
        # (`code.__new__` and `marshal.loads` also fire when an import reads a .pyc: not blocked.)
        if ev == "pickle.find_class":
            return ("code", "unpickle objects")
        if ev in ("os.kill", "os.killpg", "signal.pthread_kill"):
            return ("run", "stop another process")
        # ---- programs
        if ev in ("subprocess.Popen", "os.exec", "os.posix_spawn", "os.spawn", "pty.spawn"):
            if ev == "os.spawn":
                exe = a[1] if len(a) > 1 else None
            else:
                exe = a[0] if a else None
            if ev == "subprocess.Popen" and a and len(a) > 1 and isinstance(a[1], (list, tuple)) and a[1]:
                exe = exe or a[1][0]
            p = prog_of(exe)
            if p in al["run"] or "*" in al["run"]:
                return None
            return ("run", "run the program " + p)
        if ev == "os.system":
            cmd = a[0] if a else b""
            try:
                cmd = os.fsdecode(cmd)
            except Exception:
                cmd = ""
            first = cmd.strip().split(None, 1)[0] if cmd.strip() else ""
            p = prog_of(first)
            if "sh" in al["run"] or "*" in al["run"] or (p in al["run"] and not any(c in cmd for c in ";|&`$()<>\n")):
                return None
            return ("run", "run the command " + (p or "(empty)"))
        if ev in ("os.fork", "os.forkpty"):
            return ("run", "start another process")
        # ---- network
        if ev in ("socket.connect", "socket.sendto", "socket.bind", "socket.getaddrinfo", "socket.gethostbyname", "socket.gethostbyaddr",
                  "socket.getnameinfo", "socket.listen", "http.client.connect", "smtplib.connect", "ftplib.connect", "telnetlib.Telnet.open",
                  "imaplib.open", "poplib.connect", "urllib.Request", "webbrowser.open"):
            if ev == "socket.getaddrinfo" or ev == "socket.gethostbyname":
                host, port = a[0] if a else None, (a[1] if ev == "socket.getaddrinfo" and len(a) > 1 else None)
            elif ev in ("socket.connect", "socket.sendto", "socket.bind"):
                addr = a[1] if len(a) > 1 else None
                if not (isinstance(addr, tuple) and addr):
                    return ("net", "use a local socket file")  # AF_UNIX and the like
                host, port = host_of(addr)
            elif ev in ("http.client.connect", "smtplib.connect", "ftplib.connect", "imaplib.open", "poplib.connect", "telnetlib.Telnet.open"):
                host, port = (a[1] if len(a) > 1 else None), (a[2] if len(a) > 2 else None)
            elif ev == "urllib.Request":
                url = a[0] if a else ""
                host, port = None, None
                try:
                    rest = str(url).split("://", 1)[1] if "://" in str(url) else str(url)
                    auth = rest.split("/", 1)[0].rsplit("@", 1)[-1]
                    host = auth.rsplit(":", 1)[0] if not auth.startswith("[") else auth.split("]")[0] + "]"
                    port = auth.rsplit(":", 1)[1] if ":" in auth and not auth.startswith("[") else None
                except Exception:
                    host = "?"
            elif ev == "webbrowser.open":
                host, port = (str(a[0]).split("://", 1)[-1].split("/", 1)[0] if a else "?"), None
                if not al["net"]:
                    return ("net", "open a page in the browser (" + host + ")")
                return None
            else:
                host, port = None, None
            try:
                port_n = int(port) if port is not None and str(port).isdigit() else None
            except Exception:
                port_n = None
            if loopback(host):
                if port_n is not None and port_n in st["block_ports"]:
                    return ("net", "connect to the 3D engine's own port")
                return None
            if al["net"] and ev != "socket.bind" and ev != "socket.listen":
                return None
            label = host.decode("ascii", "replace") if isinstance(host, bytes) else str(host)
            if ev in ("socket.bind", "socket.listen"):
                return ("net", "listen for connections")
            return ("net", "connect to " + label[:80])
        # ---- files
        reads, writes = (), ()
        if ev == "open":
            path, mode, fl = (a + (None, None, None))[:3]
            if isinstance(path, int):
                return None
            wr = False
            if isinstance(mode, str):
                wr = any(c in mode for c in "wax+")
            elif isinstance(fl, int):
                wr = bool(fl & flags)
            reads, writes = ((), (path,)) if wr else ((path,), ())
        elif ev in ("os.remove", "os.rmdir", "os.mkdir", "os.chmod", "os.chown", "os.utime", "os.mkfifo", "os.mknod", "os.chflags", "os.lchflags",
                    "os.setxattr", "os.removexattr", "os.truncate", "shutil.rmtree", "shutil.chown", "tempfile.mkstemp", "tempfile.mkdtemp", "sqlite3.connect"):
            writes = (a[0],) if a else ()
        elif ev in ("os.rename", "shutil.move"):
            writes = tuple(a[:2])
        elif ev in ("os.link", "shutil.copyfile", "shutil.copytree"):
            reads, writes = (a[0],), (a[1],)
        elif ev == "os.symlink":
            writes = (a[1],) if len(a) > 1 else ()
        elif ev in ("shutil.copymode", "shutil.copystat"):
            writes = (a[1],) if len(a) > 1 else ()
        elif ev == "shutil.unpack_archive":
            reads, writes = (a[0],), ((a[1] if len(a) > 1 and a[1] else "."),)
        elif ev == "shutil.make_archive":
            writes = (a[0],)
            reads = (a[2],) if len(a) > 2 and a[2] else ()
        elif ev in ("zipfile.extract", "zipfile.extractall", "tarfile.extract", "tarfile.extractall"):
            writes = (a[-1] if a and a[-1] else ".",)
        elif ev in ("os.listdir", "os.scandir", "os.walk", "os.readlink", "pathlib.Path.glob", "pathlib.Path.rglob"):
            reads = (a[0] if a and a[0] is not None else ".",)
        elif ev == "glob.glob":
            pat = a[0] if a else ""
            try:
                pat = os.fsdecode(pat)
                cut = min([i for i in (pat.find(c) for c in "*?[") if i >= 0] or [len(pat)])
                reads = (os.path.dirname(pat[:cut]) or ".",)
            except Exception:
                reads = (".",)
        else:
            return None
        for p in reads:
            r = real(p)
            if r is None:
                continue
            if is_secret(r, st) and not read_allowed(r, st):
                return ("read", "read " + shown(p, st["home"]) + " (a place with secrets)")
        for p in writes:
            r = real(p)
            if r is None:
                continue
            if not write_ok(r, st):
                # Bytecode planted in another folder's cache would run later, unguarded: refused, but not counted
                # as something the script tried (the import system does this by itself and carries on).
                if is_pyc(r):
                    return ("quiet", "write Python's bytecode cache")
                return ("write", "write " + shown(p, st["home"]) + " (outside the project's 3D folders: exports, textures, renders, refs)")
        return None

    CLOSED = ("subprocess.", "os.system", "os.exec", "os.posix_spawn", "os.spawn", "os.fork", "pty.", "socket.", "ctypes.", "urllib.", "http.client.",
              "smtplib.", "ftplib.", "webbrowser.")

    def hook(event, args):
        tid = get_ident()
        st = states.get(tid)
        if st is None:
            c = current[0]
            if c is None or tid in snap[0]:
                return
            # A thread born while the call runs is part of the call.
            st = states[tid] = c
        if tid in busy:
            return
        busy.add(tid)
        try:
            hit = judge(event, args, st)
        except Exception:
            # The guard's own failure never stops a scene, but what it could not judge among the ways out of it
            # (a program, the network, native code) does not happen.
            hit = ("code", "do something the guard could not check (" + event + ")") if event.startswith(CLOSED) else None
        finally:
            busy.discard(tid)
        if hit is not None and hit[0] == "quiet":
            raise PermissionError("coool's 3D guard: " + hit[1] + " is not allowed here")
        if hit is not None:
            if len(st["blocked"]) < 30:
                st["blocked"].append({"k": hit[0], "w": hit[1][:200]})
            st["n"] += 1
            raise PermissionError("blocked by coool's 3D guard: it would " + hit[1] + ". This is outside the scene; ask the person in the chat if it is really needed.")

    def prepare(policy):
        home = low(policy.get("home") or "")
        project = real(policy["project"]) if policy.get("project") else None
        al = policy.get("allow") or {}
        # The project's data folders (sent by coool, the same list the wall has), not the whole project.
        wroots = [real(p) for p in (policy.get("wdirs") or []) if p]
        wroots += [real(p) for p in blender_roots + temp_roots + list(al.get("write") or []) if p and p != "*"]
        if home:
            wroots.append(home + "/.davids")
        wroots = [r for r in wroots if r]
        # Programs and scripts that run outside any call: never written, whatever the policy's roots say.
        nowrite = [home + "/.davids/bin"] if home else []
        # The same list the wall keeps read-only (sent by coool).
        nowrite += [real(p) for p in (policy.get("nowrite") or []) if p]
        try:
            import bpy
            for kind in ("SCRIPTS", "EXTENSIONS"):
                d = bpy.utils.user_resource(kind)
                if d:
                    nowrite.append(real(d))
        except Exception:
            pass
        return {
            "nowrite": [r for r in nowrite if r],
            "home": home,
            "wroots": wroots,
            "rroots": [r for r in (real(p) for p in al.get("read") or []) if r],
            "secret": [r for r in (real(p) for p in policy.get("secret") or []) if r],
            "wtop": project,
            "wfiles": [n.lower() for n in (policy.get("wfiles") or [])],
            "write_any": "*" in (al.get("write") or []),
            "block_ports": set(int(p) for p in policy.get("block_ports") or []),
            "allow": {"net": bool(al.get("net")), "run": set(str(p).lower() for p in al.get("run") or [])},
            "blocked": [],
            "n": 0,
        }

    installed = []

    def run(g, policy_json, nonce, src, fname, sink):
        """Runs `src` (the agent's code) in the namespace `g` under the policy; the exception it raised, if any, is
        appended to `sink` for the caller to raise (so the traceback shows only the agent's frames)."""
        out = sys.stdout
        policy = json.loads(policy_json)
        tid = get_ident()
        if not installed:
            sys.addaudithook(hook)
            installed.append(1)
        # Forget what finished threads left behind.
        try:
            alive = set(sys._current_frames())
            for t in [t for t in states if t not in alive]:
                del states[t]
            snap[0] = frozenset(alive)
        except Exception:
            snap[0] = frozenset((tid,))
        st = prepare(policy)
        try:
            cwd = os.getcwd()
        except Exception:
            cwd = None
        states[tid] = st
        current[0] = st
        err = None
        try:
            code = compile(src, fname, "exec", dont_inherit=True)
            exec(code, g)
        except BaseException as e:  # SystemExit and KeyboardInterrupt too: the engine decides what they mean
            err = e
        finally:
            states.pop(tid, None)
            # Threads the call started and that haven't run yet (or are asleep) stay held to its policy.
            try:
                for t in set(sys._current_frames()) - snap[0] - {tid}:
                    states.setdefault(t, st)
            except Exception:
                pass
            current[0] = None
            if cwd:
                try:
                    os.chdir(cwd)
                except Exception:
                    pass
            try:
                out.write("\n<<coool-guard:%s %s>>\n" % (nonce, json.dumps({"v": 1, "n": st["n"], "blocked": st["blocked"]})))
            except Exception:
                pass
        if err is not None:
            tb = err.__traceback__
            while tb is not None and tb.tb_frame.f_code.co_filename != fname:
                tb = tb.tb_next
            sink.append(err.with_traceback(tb))

    return run


run = _make()
