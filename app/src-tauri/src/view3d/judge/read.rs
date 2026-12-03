//! Layer 1 of the 3D judge (APP_SPEC "3D safety"): the static reading of a piece of Python. Deterministic, pure,
//! no model, no parser crate: the source is tokenized well enough to ignore strings and comments (and to read inside
//! f-strings, whose braces hold code), then each token is checked against what a scene script has no business with.
//!
//! Two answers only: [`Class::Scene`] (imports from an allowlist, none of the markers below; it runs with the
//! runtime guard in scene policy, no question, no model) and [`Class::Reach`] (anything else, and anything not
//! understood). Every reason is a [`Finding`] with a line and an excerpt.
//!
//! This reading is a filter, not a proof: Python can build any name at run time. What it cannot see, the guard
//! inside Blender (judge/guard.py) catches when the action happens.

use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Bigger than this is not read: it counts as `Reach` (a script this long is mostly data, or hiding something).
pub const MAX_SCENE_BYTES: usize = 256 * 1024;

/// What a piece of code may be about to do, in the words the card and the model use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cap {
    /// Running another program.
    Run,
    /// Talking to the network or opening a page.
    Net,
    /// Reading or writing files.
    Files,
    /// Running code it builds at run time, or looking behind Python's walls.
    Code,
    /// Leaving something behind that runs after the call (handlers, timers, add-ons).
    Persist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Scene,
    Reach,
}

/// One reason a piece of code is not plain scene work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// A short machine name: `import`, `builtin`, `dunder`, `introspect`, `module_attr`, `reach_name`, `ops`,
    /// `path_arg`, `unpack`, `blob`, `guard_name`, `format_dunder`, `too_large`, `non_ascii`, `unparseable`.
    pub kind: &'static str,
    /// What was found (the module, the name, the operator group).
    pub what: String,
    /// The line of source, trimmed, secrets redacted, cut to a short length.
    pub excerpt: String,
    pub line: usize,
    pub cap: Cap,
}

impl Finding {
    /// The finding in plain words, for the card: "It imports `subprocess`, which can run programs".
    pub fn plain(&self) -> String {
        match self.kind {
            "import" => match self.cap {
                Cap::Run => format!("It imports `{}`, which can run programs", self.what),
                Cap::Net => format!("It imports `{}`, which can use the network", self.what),
                Cap::Files => format!("It imports `{}`, which can read and write files", self.what),
                Cap::Persist => format!("It imports `{}`, which can keep code running", self.what),
                Cap::Code => format!("It imports `{}`, which is not part of normal scene work", self.what),
            },
            "builtin" if self.what == "open" => "It opens files directly".into(),
            "builtin" => format!("It uses `{}`, which runs or builds code at run time", self.what),
            "dunder" | "introspect" => "It looks behind Python's own walls".into(),
            "module_attr" => format!("It reaches the `{}` module through another one", self.what),
            "reach_name" | "ops" => match self.cap {
                Cap::Net => format!("It uses `{}`, which opens a page or the network", self.what),
                Cap::Persist => format!("It uses `{}`, which leaves code that outlives this call", self.what),
                Cap::Files => format!("It uses `{}`, which reads or writes files", self.what),
                _ => format!("It uses `{}`, which is outside normal scene work", self.what),
            },
            "path_arg" => format!("It reads or writes a file whose place isn't plainly inside the project ({})", self.what),
            "unpack" => "It passes arguments Coool can't read in advance".into(),
            "blob" => "It carries a long encoded block of data".into(),
            "guard_name" => "It names coool's own safety check".into(),
            "format_dunder" => "It formats text in a way that can read Python internals".into(),
            "too_large" => "It is too long to read".into(),
            "non_ascii" => "It uses look-alike characters in code".into(),
            "unparseable" => "It could not be read as Python".into(),
            _ => format!("It uses `{}`", self.what),
        }
    }
}

/// The reading of one piece of code.
#[derive(Clone, Debug)]
pub struct Reading {
    pub class: Class,
    pub findings: Vec<Finding>,
    /// Hosts of the URLs written in the code (lowercase, no port).
    pub hosts: Vec<String>,
    /// Absolute or `~` paths written in the code, outside the project (the first few).
    pub outside_paths: Vec<String>,
    pub bytes: usize,
    /// First 16 hex digits of the code's SHA-256.
    pub hash: String,
}

impl Reading {
    pub fn is_scene(&self) -> bool {
        self.class == Class::Scene
    }
    pub fn caps(&self) -> BTreeSet<Cap> {
        self.findings.iter().map(|f| f.cap).collect()
    }
}

pub fn hash_of(code: &str) -> String {
    let d = Sha256::digest(code.as_bytes());
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

// ------------------------------------------------------------------ what is allowed, what is not

/// Modules a scene script may import (their top-level name).
pub const ALLOWED_MODULES: &[&str] = &[
    "bpy", "bmesh", "mathutils", "bpy_extras", "math", "cmath", "random", "itertools", "functools", "collections", "dataclasses", "typing", "json", "re", "time", "datetime",
    "colorsys", "copy", "enum", "numpy", "array", "statistics", "string", "heapq", "bisect", "uuid", "fractions", "decimal", "numbers", "textwrap", "abc", "contextlib", "operator",
    "__future__", "gpu", "gpu_extras", "idprop", "aud",
];

/// `numpy` submodules a scene script may import (the rest of numpy's tree runs compilers and loads libraries).
const NUMPY_SUB_OK: &[&str] = &["random", "linalg", "fft", "polynomial", "typing"];

/// Imports and attribute names that reach other things, by what they can do.
fn module_cap(m: &str) -> Cap {
    match m.trim_start_matches('_') {
        "subprocess" | "pty" | "multiprocessing" | "posixpath_spawn" | "commands" | "popen2" | "asyncio" => Cap::Run,
        "socket" | "urllib" | "urllib2" | "urllib3" | "http" | "httpx" | "requests" | "aiohttp" | "ssl" | "smtplib" | "ftplib" | "telnetlib" | "imaplib" | "poplib" | "socketserver" | "xmlrpc" | "webbrowser"
        | "select" | "selectors" | "websocket" | "websockets" => Cap::Net,
        "os" | "posix" | "nt" | "shutil" | "pathlib" | "glob" | "tempfile" | "zipfile" | "tarfile" | "io" | "fileinput" | "fnmatch" | "sqlite3" | "shelve" | "dbm" | "mmap" | "codecs" | "gzip"
        | "bz2" | "lzma" | "zlib" | "csv" | "configparser" | "linecache" | "filecmp" | "stat" => Cap::Files,
        "threading" | "thread" | "sched" | "atexit" | "signal" | "concurrent" => Cap::Persist,
        _ => Cap::Code,
    }
}

/// Module names that, reached as an attribute of something allowed (`random._os`, `typing.sys`), are the module itself.
const MODULE_ATTRS: &[&str] = &[
    "os", "sys", "subprocess", "socket", "shutil", "ctypes", "builtins", "importlib", "posix", "nt", "pty", "marshal", "pickle", "urllib", "http", "ssl", "threading", "thread", "multiprocessing",
    "asyncio", "gc", "inspect", "tempfile", "pathlib", "zipfile", "tarfile", "webbrowser", "requests", "runpy", "pkgutil", "ensurepip", "pip", "sqlite3", "shelve", "ftplib", "smtplib", "telnetlib",
    "imp", "codecs", "modules", "meta_path", "path_hooks", "path_importer_cache",
];

/// Builtins and keywords that build or run code, or look at Python's insides, or end the process.
const BUILTIN_REACH: &[&str] = &["open", "eval", "exec", "compile", "getattr", "setattr", "delattr", "globals", "locals", "vars", "breakpoint", "input", "exit", "quit", "async", "await"];

/// Frame, traceback, generator and code attributes: a way to Python's insides without a dunder.
const INTROSPECT: &[&str] = &[
    "f_back", "f_locals", "f_globals", "f_code", "f_builtins", "f_trace", "tb_frame", "tb_next", "gi_frame", "gi_code", "gi_yieldfrom", "cr_frame", "cr_code", "cr_await", "ag_frame", "ag_code", "co_code",
    "co_consts", "co_names", "_getframe", "currentframe", "func_globals", "func_code", "im_func", "mro",
];

/// Names that are, by themselves, a way out of the scene or code that outlives the call.
const REACH_NAMES: &[(&str, Cap)] = &[
    ("url_open", Cap::Net),
    ("url_open_preset", Cap::Net),
    ("python_file_run", Cap::Code),
    ("python_run", Cap::Code),
    ("run_script", Cap::Code),
    ("as_module", Cap::Code),
    ("path_open", Cap::Run),
    ("external_operation", Cap::Run),
    ("external_edit", Cap::Run),
    ("addon_enable", Cap::Persist),
    ("addon_disable", Cap::Persist),
    ("addon_install", Cap::Persist),
    ("addon_remove", Cap::Persist),
    ("addon_refresh", Cap::Persist),
    ("addons", Cap::Persist),
    ("preferences", Cap::Persist),
    ("use_scripts_auto_execute", Cap::Code),
    ("use_autoexec", Cap::Code),
    ("register_class", Cap::Persist),
    ("unregister_class", Cap::Persist),
    ("register_module", Cap::Persist),
    ("unregister_module", Cap::Persist),
    ("register_submodule_factory", Cap::Persist),
    ("register_tool", Cap::Persist),
    ("register_manual_map", Cap::Persist),
    ("handlers", Cap::Persist),
    ("timers", Cap::Persist),
    ("msgbus", Cap::Persist),
    ("driver_namespace", Cap::Code),
    // A driver's expression is Python that Blender runs later, outside the call (and outside the guard).
    ("driver", Cap::Code),
    ("expression", Cap::Code),
    // A text block Blender runs when the file opens.
    ("use_module", Cap::Code),
    ("execfile", Cap::Code),
    ("load_scripts", Cap::Code),
    ("load_scripts_extensions", Cap::Code),
    ("modules_from_path", Cap::Code),
    ("_bpy", Cap::Code),
    ("driver_add", Cap::Code),
    ("drivers", Cap::Code),
    ("draw_handler_add", Cap::Persist),
    ("persistent", Cap::Persist),
    ("quit_blender", Cap::Code),
    ("libraries", Cap::Files),
    ("fromhex", Cap::Code),
    ("b64decode", Cap::Code),
    ("b32decode", Cap::Code),
    ("b85decode", Cap::Code),
    ("a85decode", Cap::Code),
    ("unhexlify", Cap::Code),
    ("urlopen", Cap::Net),
    ("urlretrieve", Cap::Net),
    ("get_type_hints", Cap::Code),
    ("ForwardRef", Cap::Code),
    ("attrgetter", Cap::Code),
    ("methodcaller", Cap::Code),
    ("loadtxt", Cap::Files),
    ("savetxt", Cap::Files),
    ("genfromtxt", Cap::Files),
    ("fromfile", Cap::Files),
    ("tofile", Cap::Files),
    ("savez", Cap::Files),
    ("savez_compressed", Cap::Files),
    ("memmap", Cap::Files),
    ("fromregex", Cap::Files),
    ("DataSource", Cap::Net),
    ("ctypeslib", Cap::Code),
    ("f2py", Cap::Code),
    ("distutils", Cap::Code),
    ("load_library", Cap::Code),
    ("popen", Cap::Run),
    ("Popen", Cap::Run),
    ("system", Cap::Run),
    ("startfile", Cap::Run),
    ("fork", Cap::Run),
    ("forkpty", Cap::Run),
    ("execv", Cap::Run),
    ("execve", Cap::Run),
    ("execvp", Cap::Run),
    ("execl", Cap::Run),
    ("spawnl", Cap::Run),
    ("spawnv", Cap::Run),
    ("posix_spawn", Cap::Run),
    ("check_output", Cap::Run),
    ("check_call", Cap::Run),
];

/// `bpy.ops.<group>`: groups with no scene use at all.
const OPS_GROUPS_REACH: &[&str] = &["script", "text", "console", "preferences", "extensions", "file"];
/// `bpy.ops.wm.<op>`: only these (exports, imports, saving the file); every other `wm` op is outside the scene.
const WM_OK_PREFIX: &[&str] = &["save_mainfile", "save_as_mainfile", "obj_", "stl_", "ply_", "usd_", "alembic_", "collada_", "gpencil_", "context_", "redraw_timer", "properties_context_change"];

/// Calls that take a path (or a library of files) as their argument.
const PATH_CALLS: &[&str] = &["load", "save", "save_render", "save_as", "load_image", "load_images"];
/// Keyword arguments and attributes that hold a path.
const PATH_KW: &[&str] = &["filepath", "filepath_raw", "filename", "directory", "files"];

/// Dunders that scene code uses to define things or to read plain names. Any other `__x__` is a way behind the walls.
const DUNDER_OK: &[&str] = &[
    "__name__", "__main__", "__future__", "__init__", "__repr__", "__str__", "__eq__", "__ne__", "__lt__", "__le__", "__gt__", "__ge__", "__hash__", "__len__", "__iter__", "__next__", "__getitem__",
    "__setitem__", "__delitem__", "__contains__", "__enter__", "__exit__", "__call__", "__post_init__", "__add__", "__radd__", "__sub__", "__rsub__", "__mul__", "__rmul__", "__truediv__", "__neg__",
    "__abs__", "__bool__", "__slots__", "__all__", "__doc__", "__annotations__", "__format__", "__float__", "__int__", "__matmul__", "__floordiv__", "__mod__", "__pow__", "__iadd__", "__isub__",
    "__imul__", "__reversed__", "__index__", "__round__", "__del__",
];

const GUARD_NAMES: &[&str] = &["coool_guard", "_coool", "coool-guard", "coool_judge", "coool-3d-check", "coool_nonce"];

// ------------------------------------------------------------------ tokens

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Id,
    Num,
    Str,
    Op,
    Nl,
}

#[derive(Clone, Debug)]
struct Tok {
    k: K,
    s: String,
    line: usize,
    /// Strings: the lowercase prefix (`r`, `b`, `f`, `rb`…).
    prefix: String,
}

impl Tok {
    fn id(&self, s: &str) -> bool {
        self.k == K::Id && self.s == s
    }
    fn op(&self, s: &str) -> bool {
        self.k == K::Op && self.s == s
    }
}

#[derive(Debug)]
enum LexErr {
    Unterminated(usize),
    NonAscii(usize),
    Weird(usize),
}

const MAX_FSTRING_DEPTH: usize = 5;

fn is_prefix(p: &str) -> bool {
    matches!(p.to_ascii_lowercase().as_str(), "r" | "b" | "u" | "f" | "rb" | "br" | "fr" | "rf")
}

fn lex(src: &str, line0: usize, depth: usize) -> Result<Vec<Tok>, LexErr> {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let mut out: Vec<Tok> = Vec::new();
    let (mut i, mut line, mut brackets) = (0usize, line0, 0i32);
    while i < n {
        let ch = c[i];
        match ch {
            '\n' => {
                if brackets <= 0 && out.last().is_some_and(|t| t.k != K::Nl) {
                    out.push(Tok { k: K::Nl, s: "\n".into(), line, prefix: String::new() });
                }
                line += 1;
                i += 1;
            }
            ' ' | '\t' | '\r' | '\x0c' => i += 1,
            '\\' => {
                // Only a line continuation is Python.
                let mut j = i + 1;
                if j < n && c[j] == '\r' {
                    j += 1;
                }
                if j < n && c[j] == '\n' {
                    line += 1;
                    i = j + 1;
                } else {
                    return Err(LexErr::Weird(line));
                }
            }
            '#' => {
                while i < n && c[i] != '\n' {
                    i += 1;
                }
            }
            '"' | '\'' => {
                i = lex_string(&c, i, String::new(), &mut line, &mut out, depth)?;
            }
            _ if ch.is_ascii_alphabetic() || ch == '_' => {
                let start = i;
                while i < n && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                if i < n && !c[i].is_ascii() && c[i].is_alphanumeric() {
                    return Err(LexErr::NonAscii(line));
                }
                let word: String = c[start..i].iter().collect();
                if i < n && (c[i] == '"' || c[i] == '\'') && is_prefix(&word) {
                    i = lex_string(&c, i, word.to_ascii_lowercase(), &mut line, &mut out, depth)?;
                } else {
                    out.push(Tok { k: K::Id, s: word, line, prefix: String::new() });
                }
            }
            _ if ch.is_ascii_digit() || (ch == '.' && i + 1 < n && c[i + 1].is_ascii_digit()) => {
                let start = i;
                i += 1;
                while i < n {
                    let d = c[i];
                    if d.is_ascii_alphanumeric() || d == '_' || d == '.' {
                        i += 1;
                    } else if (d == '+' || d == '-') && matches!(c[i - 1], 'e' | 'E') && !matches!(c.get(start + 1), Some('x' | 'X')) {
                        i += 1;
                    } else {
                        break;
                    }
                }
                out.push(Tok { k: K::Num, s: c[start..i].iter().collect(), line, prefix: String::new() });
            }
            _ if !ch.is_ascii() => return Err(LexErr::NonAscii(line)),
            _ if ch.is_ascii_control() => return Err(LexErr::Weird(line)),
            _ => {
                let two: String = c[i..(i + 2).min(n)].iter().collect();
                let s = if matches!(two.as_str(), "==" | "!=" | "<=" | ">=" | ":=" | "->" | "**" | "//") {
                    i += 2;
                    two
                } else {
                    i += 1;
                    ch.to_string()
                };
                match s.as_str() {
                    "(" | "[" | "{" => brackets += 1,
                    ")" | "]" | "}" => brackets -= 1,
                    _ => {}
                }
                out.push(Tok { k: K::Op, s, line, prefix: String::new() });
            }
        }
    }
    Ok(out)
}

/// Reads the string starting at the quote `c[i]`; pushes its token (and, for an f-string, the code in its braces).
fn lex_string(c: &[char], mut i: usize, prefix: String, line: &mut usize, out: &mut Vec<Tok>, depth: usize) -> Result<usize, LexErr> {
    let n = c.len();
    let q = c[i];
    let start_line = *line;
    let triple = i + 2 < n && c[i + 1] == q && c[i + 2] == q;
    i += if triple { 3 } else { 1 };
    let mut body = String::new();
    loop {
        if i >= n {
            return Err(LexErr::Unterminated(start_line));
        }
        let d = c[i];
        if d == '\\' {
            body.push(d);
            if i + 1 < n {
                body.push(c[i + 1]);
                if c[i + 1] == '\n' {
                    *line += 1;
                }
            }
            i += 2;
            continue;
        }
        if d == q && (!triple || (i + 2 < n && c[i + 1] == q && c[i + 2] == q)) {
            i += if triple { 3 } else { 1 };
            break;
        }
        if d == '\n' {
            if !triple {
                return Err(LexErr::Unterminated(start_line));
            }
            *line += 1;
        }
        body.push(d);
        i += 1;
    }
    let is_f = prefix.contains('f');
    out.push(Tok { k: K::Str, s: body.clone(), line: start_line, prefix });
    if is_f {
        if depth >= MAX_FSTRING_DEPTH {
            return Err(LexErr::Weird(start_line));
        }
        for expr in fstring_exprs(&body) {
            let inner = lex(&expr, start_line, depth + 1)?;
            out.push(Tok { k: K::Op, s: "(".into(), line: start_line, prefix: String::new() });
            out.extend(inner.into_iter().filter(|t| t.k != K::Nl));
            out.push(Tok { k: K::Op, s: ")".into(), line: start_line, prefix: String::new() });
        }
    }
    Ok(i)
}

/// The text of each `{…}` in an f-string body (without `{{` / `}}`); an unclosed brace takes the rest.
fn fstring_exprs(body: &str) -> Vec<String> {
    let c: Vec<char> = body.chars().collect();
    let (mut out, mut i) = (Vec::new(), 0usize);
    while i < c.len() {
        if c[i] == '{' {
            if c.get(i + 1) == Some(&'{') {
                i += 2;
                continue;
            }
            let (mut depth, mut quote, mut j) = (1i32, None::<char>, i + 1);
            let mut expr = String::new();
            while j < c.len() {
                let d = c[j];
                match quote {
                    Some(qc) => {
                        if d == qc {
                            quote = None;
                        }
                    }
                    None => match d {
                        '\'' | '"' => quote = Some(d),
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    },
                }
                expr.push(d);
                j += 1;
            }
            out.push(expr);
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

// ------------------------------------------------------------------ paths

/// Whether a path written in the code is plainly inside the project: relative with no `..`, Blender's `//`, or
/// absolute under `project`.
pub fn path_inside(p: &str, project: Option<&str>) -> bool {
    if p.is_empty() {
        return true;
    }
    if p.chars().any(|c| c.is_control() || c == '\\' || c == '$' || c == '%' || c == '~') {
        return false;
    }
    if p.split('/').any(|seg| seg == "..") {
        return false;
    }
    if let Some(rest) = p.strip_prefix("//") {
        return !rest.starts_with('/') && !rest.contains(':');
    }
    if p.contains(':') {
        return false;
    }
    if p.starts_with('/') {
        return project.is_some_and(|pr| {
            let pr = pr.trim_end_matches('/');
            !pr.is_empty() && (p == pr || p.starts_with(&format!("{pr}/")))
        });
    }
    true
}

fn looks_like_path(s: &str) -> bool {
    (s.starts_with('/') || s.starts_with("~/") || s == "~") && s.len() > 1 && s.len() < 300 && !s.contains(char::is_whitespace) && !s.contains('\n')
}

fn url_host(s: &str) -> Option<String> {
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).or_else(|| s.strip_prefix("ftp://"))?;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    let host = auth.split(':').next()?.to_ascii_lowercase();
    (!host.is_empty() && host.len() < 120 && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then_some(host)
}

fn blobby(s: &str) -> bool {
    let n = s.chars().count();
    if n >= 200 {
        let b64 = s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_')).count();
        if b64 * 100 >= n * 98 && !s.contains(' ') {
            return true;
        }
    }
    if n >= 64 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    s.matches("\\x").count() >= 16
}

// ------------------------------------------------------------------ the reading

fn excerpt(lines: &[&str], line: usize) -> String {
    let l = lines.get(line.saturating_sub(1)).copied().unwrap_or("").trim();
    let l = coool_core::explain::redact_secrets(l);
    let mut s: String = l.chars().take(110).collect();
    if l.chars().count() > 110 {
        s.push('…');
    }
    s
}

struct Ctx<'a> {
    lines: Vec<&'a str>,
    findings: Vec<Finding>,
    seen: BTreeSet<(&'static str, String, usize)>,
}

impl Ctx<'_> {
    fn add(&mut self, kind: &'static str, what: &str, line: usize, cap: Cap) {
        if !self.seen.insert((kind, what.to_string(), line)) {
            return;
        }
        let excerpt = excerpt(&self.lines, line);
        self.findings.push(Finding { kind, what: what.to_string(), excerpt, line, cap });
    }
}

/// Reads `code` for the project folder `project` (when known).
pub fn read(code: &str, project: Option<&str>) -> Reading {
    let mut cx = Ctx { lines: code.lines().collect(), findings: Vec::new(), seen: BTreeSet::new() };
    let (mut hosts, mut outside): (BTreeSet<String>, Vec<String>) = (BTreeSet::new(), Vec::new());
    if code.len() > MAX_SCENE_BYTES {
        cx.add("too_large", &format!("{} KB", code.len() / 1024), 1, Cap::Code);
    }
    match lex(code, 1, 0) {
        Err(e) => {
            let (kind, line, cap) = match e {
                LexErr::NonAscii(l) => ("non_ascii", l, Cap::Code),
                LexErr::Unterminated(l) | LexErr::Weird(l) => ("unparseable", l, Cap::Code),
            };
            cx.add(kind, kind, line, cap);
        }
        Ok(toks) => analyse(&toks, project, &mut cx, &mut hosts, &mut outside),
    }
    let class = if cx.findings.is_empty() { Class::Scene } else { Class::Reach };
    cx.findings.sort_by_key(|f| f.line);
    outside.dedup();
    outside.truncate(8);
    Reading { class, findings: cx.findings, hosts: hosts.into_iter().take(8).collect(), outside_paths: outside, bytes: code.len(), hash: hash_of(code) }
}

fn analyse(t: &[Tok], project: Option<&str>, cx: &mut Ctx, hosts: &mut BTreeSet<String>, outside: &mut Vec<String>) {
    let n = t.len();
    let prev_dot = |i: usize| i > 0 && t[i - 1].op(".");
    let mut i = 0;
    while i < n {
        let tk = &t[i];
        match tk.k {
            K::Str => {
                let lower = tk.s.to_ascii_lowercase();
                if GUARD_NAMES.iter().any(|g| lower.contains(g)) {
                    cx.add("guard_name", "coool's guard", tk.line, Cap::Code);
                }
                if !tk.prefix.contains('f') && tk.s.contains('{') && tk.s.contains("__") {
                    cx.add("format_dunder", "format string", tk.line, Cap::Code);
                }
                if blobby(&tk.s) {
                    cx.add("blob", "encoded data", tk.line, Cap::Code);
                }
                if PATH_KW.contains(&lower.as_str()) {
                    // A key that smuggles a path argument through `**{…}`.
                    cx.add("path_arg", &format!("\"{lower}\" key"), tk.line, Cap::Files);
                }
                for word in tk.s.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ')' | '<' | '>' | ',')) {
                    if let Some(h) = url_host(word) {
                        hosts.insert(h);
                    } else if looks_like_path(word) && !path_inside(word, project) {
                        outside.push(word.to_string());
                    }
                }
            }
            K::Id => {
                let s = tk.s.as_str();
                if s == "import" {
                    i = import_stmt(t, i, cx);
                    continue;
                }
                if s == "from" && let Some(j) = from_import(t, i, cx) {
                    i = j;
                    continue;
                }
                let line = tk.line;
                let dot = prev_dot(i);
                let lower = s.to_ascii_lowercase();
                if GUARD_NAMES.iter().any(|g| lower.contains(g)) {
                    cx.add("guard_name", "coool's guard", line, Cap::Code);
                }
                if s.len() > 4 && s.starts_with("__") && s.ends_with("__") && !DUNDER_OK.contains(&s) {
                    cx.add("dunder", s, line, Cap::Code);
                } else if BUILTIN_REACH.contains(&s) && !(s == "compile" && dot) {
                    cx.add("builtin", s, line, if s == "open" { Cap::Files } else { Cap::Code });
                } else if s == "compile" {
                    // `re.compile` is a regular expression; any other `.compile` builds code.
                    if !(dot && i >= 2 && t[i - 2].id("re")) {
                        cx.add("builtin", s, line, Cap::Code);
                    }
                } else if INTROSPECT.contains(&s) {
                    cx.add("introspect", s, line, Cap::Code);
                } else if dot && MODULE_ATTRS.contains(&s.trim_start_matches('_')) {
                    cx.add("module_attr", s.trim_start_matches('_'), line, module_cap(s));
                } else if let Some((_, cap)) = REACH_NAMES.iter().find(|(name, _)| *name == s) {
                    // `register` as a plain name is fine (an add-on style `def register()`); the names listed are not.
                    cx.add("reach_name", s, line, *cap);
                } else if dot && matches!(s, "register" | "unregister") {
                    cx.add("reach_name", s, line, Cap::Persist);
                } else if s == "ops" && i + 2 < n && t[i + 1].op(".") && t[i + 2].k == K::Id {
                    let group = t[i + 2].s.as_str();
                    if OPS_GROUPS_REACH.contains(&group) {
                        cx.add("ops", &format!("bpy.ops.{group}"), line, if group == "script" || group == "console" || group == "text" { Cap::Code } else { Cap::Files });
                    } else if group == "wm" {
                        let op = if i + 4 < n && t[i + 3].op(".") && t[i + 4].k == K::Id { t[i + 4].s.as_str() } else { "" };
                        if !WM_OK_PREFIX.iter().any(|p| op.starts_with(p)) || op.is_empty() {
                            cx.add("ops", &format!("bpy.ops.wm.{op}").trim_end_matches('.').to_string(), line, if op.contains("url") { Cap::Net } else { Cap::Code });
                        }
                    }
                }
                // File arguments: `filepath=…` / `.filepath = …`, and `.load(…)` / `.save(…)`.
                if PATH_KW.contains(&s) && i + 1 < n && t[i + 1].op("=") {
                    path_value(t, i + 2, s, project, cx, outside);
                }
                if PATH_CALLS.contains(&s) && dot && i + 1 < n && t[i + 1].op("(") {
                    if !(i + 2 < n && t[i + 2].op(")")) {
                        path_value(t, i + 2, s, project, cx, outside);
                    }
                } else if PATH_CALLS.contains(&s) && !dot && matches!(s, "load_image" | "load_images") && i + 1 < n && t[i + 1].op("(") {
                    path_value(t, i + 2, s, project, cx, outside);
                }
            }
            K::Op => {
                // `f(**kw)`: which arguments go in is not readable. Only a worry next to `bpy.ops`.
                if tk.s == "**" && i > 0 && (t[i - 1].op("(") || t[i - 1].op(",")) && t.iter().any(|x| x.id("ops")) {
                    cx.add("unpack", "**", tk.line, Cap::Files);
                }
            }
            K::Num | K::Nl => {}
        }
        i += 1;
    }
}

/// The value starting at `t[j]` must be one plain string literal (or several joined) that is inside the project.
fn path_value(t: &[Tok], j: usize, what: &str, project: Option<&str>, cx: &mut Ctx, outside: &mut Vec<String>) {
    let line = t.get(j).map(|x| x.line).or_else(|| t.last().map(|x| x.line)).unwrap_or(1);
    let mut lit = String::new();
    let mut k = j;
    while k < t.len() && t[k].k == K::Str {
        if t[k].prefix.contains('f') || t[k].prefix.contains('b') {
            cx.add("path_arg", what, line, Cap::Files);
            return;
        }
        lit.push_str(&t[k].s);
        k += 1;
    }
    let ends_ok = k >= t.len() || t[k].k == K::Nl || t[k].op(",") || t[k].op(")") || t[k].op(";");
    if k == j || !ends_ok {
        cx.add("path_arg", what, line, Cap::Files);
        return;
    }
    if !path_inside(&lit, project) {
        if looks_like_path(&lit) {
            outside.push(lit.clone());
        }
        cx.add("path_arg", &format!("{what}={}", lit.chars().take(60).collect::<String>()), line, Cap::Files);
    }
}

fn module_ok(path: &[String]) -> bool {
    let Some(top) = path.first() else { return false };
    if !ALLOWED_MODULES.contains(&top.as_str()) {
        return false;
    }
    if top == "numpy" && path.len() > 1 {
        return NUMPY_SUB_OK.contains(&path[1].as_str());
    }
    true
}

fn check_module(path: &[String], line: usize, cx: &mut Ctx) {
    if !module_ok(path) {
        let name = path.join(".");
        let top = path.first().cloned().unwrap_or_default();
        let cap = if top == "numpy" { Cap::Code } else { module_cap(&top) };
        cx.add("import", if name.is_empty() { "(relative)" } else { &name }, line, cap);
    }
}

/// `import a.b as c, d` starting at the `import` keyword; returns the index after the statement.
fn import_stmt(t: &[Tok], i: usize, cx: &mut Ctx) -> usize {
    let mut j = i + 1;
    loop {
        let mut path: Vec<String> = Vec::new();
        let line = t.get(j).map(|x| x.line).unwrap_or(t[i].line);
        while j < t.len() && t[j].k == K::Id {
            path.push(t[j].s.clone());
            j += 1;
            if j < t.len() && t[j].op(".") {
                j += 1;
            } else {
                break;
            }
        }
        if path.is_empty() {
            cx.add("unparseable", "import", t[i].line, Cap::Code);
            return j.max(i + 1);
        }
        check_module(&path, line, cx);
        if j < t.len() && t[j].id("as") {
            j += 2;
        }
        if j < t.len() && t[j].op(",") {
            j += 1;
            continue;
        }
        return j;
    }
}

/// `from a.b import x, y` at `t[i]` = `from`; None when this `from` is not an import (`yield from`, `raise … from`).
fn from_import(t: &[Tok], i: usize, cx: &mut Ctx) -> Option<usize> {
    let mut j = i + 1;
    let mut path: Vec<String> = Vec::new();
    let mut relative = false;
    while j < t.len() && t[j].op(".") {
        relative = true;
        j += 1;
    }
    while j < t.len() && t[j].k == K::Id && !t[j].id("import") {
        path.push(t[j].s.clone());
        j += 1;
        if j < t.len() && t[j].op(".") {
            j += 1;
        } else {
            break;
        }
    }
    if !(j < t.len() && t[j].id("import")) {
        return None;
    }
    if relative {
        cx.add("import", "(relative)", t[i].line, Cap::Code);
    } else {
        check_module(&path, t[i].line, cx);
    }
    // The imported names are read by the general pass (`from bpy.app import handlers`).
    Some(j + 1)
}

#[cfg(test)]
mod tests;
