//! The lane wall (APP_SPEC "Ladder 3"): `coool --coool-lane-wall <read-only|workspace-write> <dir> [--] <command…>`
//! runs a helper lane's command inside the macOS sandbox. OpenCode has no sandbox of its own and its default agent
//! edits files and runs commands without asking; Antigravity's (`agy`) sandbox is opt-in and covers only its shell
//! commands. So Ladder only ever offers either behind this wall.
//!
//! The wrapper trusts neither its caller nor the lane:
//! - The home folder is the account's (the password database), never `$HOME`.
//! - The program must be an installed OpenCode or Antigravity CLI where coool knows to find it (the same file, by
//!   device and inode; a name alone proves nothing), and that file picks the profile ([`resolve`]).
//! - Its arguments must be exactly one of the shapes coool's lanes use ([`agy_args`], [`opencode_args`]); anything
//!   else is refused, `--` included. Antigravity gets its no-commands rule first and stdin is `/dev/null`.
//! - An OpenCode chat has one form of its own ([`opencode_acp_args`], APP_SPEC "Ladder 3.7" and "3.8"): stdin the
//!   caller's pipe, its server password by name, the wall's own config for its mode ([`acp_env`]: `read-only` denies
//!   edits, `workspace-write` makes OpenCode ask coool's policy about each), its one port ([`acp_rules`]).
//! - An Antigravity chat has one form of its own ([`agy_acp_args`], APP_SPEC "Ladder 3.11"): exactly `agy acp
//!   --gemini-dir <its own state folder>`, stdin the caller's pipe, the Antigravity lane profile plus [`agy_acp_rules`]:
//!   no program starts but agy itself, so its own shell, hooks and MCP servers start nothing; only its own
//!   engine listens, on this Mac. Only where Antigravity chats are on.
//! - Every Antigravity run (a lane, a chat, a status call) runs on a state folder of its own (APP_SPEC "Ladder 3.15",
//!   [`coool_core::agyhome`]): a lane's in its fresh temp folder, a chat's in coool's data folder; seeded with a copy of
//!   coool's own Antigravity login (never the person's) and, after a run that ended normally, a refreshed token copied
//!   back. The person's own agy folders (`~/.gemini`, `~/.antigravity`, `~/.cache/antigravity`), the keychains, the
//!   keychain services and `/usr/bin/security` are closed to it.
//! - An OpenCode build chat's commands run one by one in the command wall (`coool --coool-command-wall`,
//!   [`command_plan`], [`run_command`]): a lane profile with no tool of its own, the project writable but its
//!   protected names, OpenCode's and the other CLIs' folders closed, no connection to the chat's own ports.
//! - The environment is built from an allowlist ([`lane_env`]): `HOME` is the real home and `TMPDIR` a fresh private
//!   folder of the lane's own (never the caller's `$TMPDIR`).
//! - The folder must be a project: not `/`, the home folder or above it, nothing inside a dot-folder or `~/Library`,
//!   no secret inside it, not a system or app folder, not inside a `.git` folder ([`plan`]).
//!
//! The profile (a pure function of a [`Spec`], built like the 3D engine's in view3d/wall.rs and with its quoting)
//! starts from `(allow default)` (the network stays open: the model is remote) and takes away, the last matching rule
//! winning:
//! - reading anything in the home folder, dot-folders included (its own listing and every name's metadata stay
//!   visible), and the account's private temp and cache folders, except the project, its git folders, the lane's temp
//!   folder, the toolchains' folders ([`TOOLCHAINS`]: `~/.cargo`, `~/.rustup`, `~/.npm`, `~/go`, some `~/Library`
//!   caches and SDKs…, and dot-folder toolchains on `PATH`), the tool's own folders ([`OPENCODE_READS`], Antigravity's
//!   own state folder). The person's git settings are never read: the lane gets a
//!   filtered copy ([`crate::wallshare::write_git_config`], `GIT_CONFIG_GLOBAL`), and a repository settings file with
//!   a password or token in a URL is closed;
//! - every write, except the lane's private temp folder, the tool's own state folders (never what it would run or
//!   load as settings next time: binaries, plugins, skills, settings, hooks), a few device nodes and, with
//!   `workspace-write`, the folder;
//! - in that folder, at any depth and in any letter case: `.git` (all of it: a lane never writes git's own files),
//!   `.gitattributes`, `.gitmodules`, the agents' instructions and settings (`CLAUDE.md`, `CLAUDE.local.md`,
//!   `AGENTS.md`, `AGENTS.override.md`, `GEMINI.md`, `.claude`, `.codex`, `.gemini`, `.opencode`, `.agents`,
//!   `.cursor`, `opencode.json(c)`, `.mcp.json`, `coool.json`, …), the hook runners' folders (`.husky`,
//!   `.githooks`, lefthook, pre-commit), `.vscode`, `skills` at the top, and the folder itself;
//! - with `read-only`, every write in the folder;
//! - reading and writing the person's secrets (canonical: a symlinked `~/.ssh` is covered where it points):
//!   `~/.ssh`, `~/.aws`, `~/.gnupg`, keychains, the other CLIs' logins (`~/.claude`, `~/.codex`, `~/.gemini`; for
//!   Antigravity also OpenCode's folders and its own in the home folder), cloud and package credentials, shell
//!   histories, browsers, mail, accounts and coool's own folders (but an Antigravity run's own state folder there);
//! - terminals, opening apps, Apple events, submitting launchd jobs (and running `launchctl`), running
//!   `/usr/bin/security`, signalling processes outside the lane, the pasteboard and the keychain services, and every
//!   unix socket but the system resolver's and the lane's own (no tmux, Docker, SSH or GPG agents). An Antigravity
//!   lane also runs with its own permission layer set to refuse every shell command ([`AGY_SETTINGS`]).
//! - writing or reading preferences (through `cfprefsd`, past the file rules) but the global domain; anything about
//!   other processes; renaming, removing or cloning a directory outside the folder (so a tree prepared elsewhere can't
//!   be moved in whole past the name rules) ([`crate::wallshare`]).
//!
//! The lane's `PATH` starts with the system's folders and drops the folders it can write ([`lane_path`]).
//!
//! Every path is canonical and written as an escaped string ([`crate::view3d::wall::sb_str`]): a folder named with
//! quotes and parentheses can't end its string and add a rule; a path that can't be written safely is refused.

use crate::view3d::wall::{SANDBOX_EXEC, canonical, join, levels, lit, sb_str, sub};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const FLAG: &str = coool_core::lanes::WALL_FLAG;

/// In the folder, at any depth and in any letter case: never written (git's own files and what git, the agents, the
/// hook runners, direnv and the editor read as instructions or run by themselves). The same list coool's ACP policy
/// refuses edits to (`coool_core::chat::WALL_NOTES`): one list, two lines of defence.
pub const NOTES: &[&str] = coool_core::chat::WALL_NOTES;
/// At the folder's top only (a `skills` folder deeper down is ordinary code).
pub const TOP_NOTES: &[&str] = coool_core::chat::TOP_NOTES;

/// Under the home folder: never read or written (secrets, the other CLIs' logins, browsers, coool's own folders).
pub const SECRETS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    ".pgpass",
    ".my.cnf",
    ".boto",
    ".s3cfg",
    ".oci",
    ".password-store",
    ".claude",
    ".codex",
    ".gemini",
    ".config/claude",
    ".config/git/credentials",
    ".config/gcloud",
    ".config/gh",
    ".config/hub",
    ".config/op",
    ".config/configstore",
    ".config/stripe",
    ".config/doctl",
    ".config/netlify",
    ".config/supabase",
    ".supabase",
    ".vercel",
    ".netlify",
    ".fly",
    ".wrangler",
    ".terraform.d",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".gem/credentials",
    ".m2/settings.xml",
    ".m2/settings-security.xml",
    ".gradle/gradle.properties",
    ".composer/auth.json",
    ".config/composer/auth.json",
    ".android/adbkey",
    ".Trash",
    ".local/share/fish/fish_history",
    "Library/Keychains",
    "Library/Cookies",
    "Library/HTTPStorages",
    "Library/Safari",
    "Library/Mail",
    "Library/Messages",
    "Library/Accounts",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Mobile Documents",
    "Library/Application Support/Google",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Arc",
    "Library/Application Support/Firefox",
    "Library/Application Support/com.operasoftware.Opera",
    "Library/Application Support/AddressBook",
    "Library/Application Support/com.apple.TCC",
    "Library/Application Support/1Password",
    "Library/Application Support/com.vercel.cli",
    // coool's own folders: approvals, settings, chats, logs.
    "Library/Application Support/coool",
    "Library/Application Support/sh.coool.app",
    "Library/Preferences/sh.coool.app.plist",
    "Library/Caches/sh.coool.app",
    "Library/Logs/sh.coool.app",
    "Library/WebKit/sh.coool.app",
];
/// Under the home folder, every name starting so (backups, histories, sessions, `.env.local`…): never read or written.
pub const SECRET_PREFIXES: &[&str] = &[".claude.json", ".env", ".zsh_history", ".zsh_sessions", ".bash_history", ".bash_sessions", ".python_history", ".node_repl_history", ".psql_history", ".mysql_history", ".sqlite_history", ".lesshst", ".viminfo"];

/// OpenCode's own folders under the home folder (its database, logs, snapshots, tool output, cache): writable.
pub const OWN: &[&str] = &[".local/share/opencode", ".local/state/opencode", ".cache/opencode"];
/// Inside those, what a lane must never write: what OpenCode runs or loads next time (its downloaded programs,
/// packages, its login).
pub const OWN_KEEP: &[&str] = &[".local/share/opencode/bin", ".cache/opencode/bin", ".local/share/opencode/auth.json", ".local/share/opencode/mcp-auth.json", ".cache/opencode/package.json", ".cache/opencode/bun.lock", ".cache/opencode/bun.lockb"];
/// OpenCode's folders as Antigravity's secrets (its login and its conversations).
pub const OPENCODE_SECRETS: &[&str] = &[".local/share/opencode", ".local/state/opencode", ".cache/opencode", ".config/opencode"];
/// The keychain and credential services every wall denies (APP_SPEC "Ladder 3.15"): those registered in macOS 27's
/// `/System/Library/LaunchDaemons` and `LaunchAgents` that serve keychain items, tokens or shared credentials
/// (securityd's, secd, the keychain sync and sharing services, the security agents, CryptoTokenKit's, shared web
/// credentials), and the older names. Not trustd: Go's TLS (agy's) can't check a certificate without it (tried).
pub const KEYCHAIN_SERVICES: &[&str] = &[
    "com.apple.SecurityServer", "com.apple.securityd", "com.apple.securityd.xpc", "com.apple.securityd.general", "com.apple.securityd.systemkeychain", "com.apple.securityd.ckks", "com.apple.securityd.sos", "com.apple.securityd.aps", "com.apple.secd",
    "com.apple.security.octagon", "com.apple.security.sos", "com.apple.security.cloudkeychainproxy3", "com.apple.security.keychainsyncingoveridsproxy", "com.apple.security.keychain-sharing", "com.apple.security.kcsharing", "com.apple.security.KeychainStasher",
    "com.apple.security.agent", "com.apple.security.agent.login", "com.apple.security.authhost", "com.apple.security.escrow-update", "com.apple.keychainsharingmessagingd",
    "com.apple.ctkd.token-client", "com.apple.ctkd.slot-client", "com.apple.ctkd.slot-registry", "com.apple.CryptoTokenKit.AuthenticationHintsProvider", "com.apple.CryptoTokenKit.AuthenticationHintsProvider.agent.libxpc", "com.apple.CryptoTokenKit.AuthenticationHintsProvider.daemon.libxpc", "com.apple.CryptoTokenKit.IntermediateKey",
    "com.apple.SharedWebCredentials", "com.apple.AuthenticationServices.CredentialSharingGroups", "com.apple.LocalAuthentication.apctk",
];

/// In an Antigravity run's own state folder (`.gemini`, its `antigravity-cli` and `config` folders): what agy loads at
/// its next start, never written by the run (APP_SPEC "Ladder 3.15").
pub const AGY_LOADS: &[&str] = &["settings.json", "mcp_config.json", "hooks.json", "hooks", "plugins.json", "plugins", "skills", "rules", "workflows", "GEMINI.md", "AGENTS.md", ".env"];
/// The person's own Antigravity folders (their agy login, conversations, memory, settings; the editor's): never read
/// nor written by any wall. coool runs agy on a state folder of its own ([`coool_core::agyhome`]).
pub const AGY_PERSON: &[&str] = &[".gemini", ".antigravity", ".cache/antigravity", ".config/agy"];

/// What a command of the command wall never reads or writes beyond [`SECRETS`]: every CLI's own folders (OpenCode's
/// login and settings, Antigravity's).
pub const COMMAND_SECRETS: &[&str] = &[".opencode", ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode", ".antigravity", ".cache/antigravity", ".config/agy", ".gemini"];

/// OpenCode's folders under the home folder: readable by an OpenCode lane (its program, settings, state and login).
pub const OPENCODE_READS: &[&str] = &[".opencode", ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode"];

/// An Antigravity lane's or status call's own state folder, in its fresh temp folder.
pub const AGY_RUN_DIR: &str = "agy";

/// Under the home folder, read by builds and toolchains (and the system's text encoding): readable, never written.
/// Every other entry of the home folder, dot-folders included, is closed to reading.
pub const TOOLCHAINS: &[&str] = &[
    ".CFUserTextEncoding",
    ".cargo",
    ".rustup",
    ".npm-global",
    ".npm",
    ".nvm",
    ".volta",
    ".fnm",
    ".local/share/fnm",
    ".bun",
    ".deno",
    ".local/bin",
    ".local/share/pnpm",
    ".local/share/uv",
    ".local/share/mise",
    ".pyenv",
    ".rbenv",
    ".rvm",
    ".asdf",
    ".sdkman",
    ".jenv",
    ".gem",
    ".cocoapods",
    ".gradle",
    ".m2",
    ".swiftpm",
    ".cache/uv",
    ".cache/pip",
    ".cache/node",
    ".cache/pnpm",
    ".cache/yarn",
    ".cache/prisma",
    ".gitignore_global",
    ".config/git/ignore",
    ".config/git/attributes",
    "go",
    "Library/Caches/go-build",
    "Library/Caches/pip",
    "Library/Caches/pypoetry",
    "Library/Caches/Yarn",
    "Library/Caches/pnpm",
    "Library/Caches/node-gyp",
    "Library/Caches/ms-playwright",
    "Library/Caches/deno",
    "Library/Caches/typescript",
    "Library/Caches/Homebrew",
    "Library/Caches/CocoaPods",
    "Library/Caches/org.swift.swiftpm",
    "Library/Developer/Xcode",
    "Library/Developer/Toolchains",
    "Library/Python",
    "Library/pnpm",
    "Library/Android/sdk",
    "Library/org.swift.swiftpm",
];

/// Which lane runs in the wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Opencode,
    Antigravity,
    /// One command of an OpenCode build chat's `run` tool (the command wall): no tool folders of its own at all.
    Command,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Tool::Opencode => "opencode",
            Tool::Antigravity => "agy",
            Tool::Command => "sh",
        }
    }
    /// Where coool knows each CLI's installer puts it (the home folder's first, then Homebrew's).
    pub fn installs(self, home: &Path) -> Vec<PathBuf> {
        let rel: &[&str] = match self {
            Tool::Opencode => &[".opencode/bin/opencode", ".local/bin/opencode", ".bun/bin/opencode", ".npm-global/bin/opencode"],
            Tool::Antigravity => &[".local/bin/agy"],
            Tool::Command => return Vec::new(),
        };
        let mut v: Vec<PathBuf> = rel.iter().map(|r| home.join(r)).collect();
        v.extend(["/opt/homebrew/bin", "/usr/local/bin"].iter().map(|d| Path::new(d).join(self.name())));
        v
    }
}

/// The program a lane names, resolved: `agy` or `opencode` (exactly) is the first installed copy coool knows; an
/// absolute path must be one of those same files (device and inode, so neither a symlink nor a name in another
/// letter case decides). Anything else is refused. Returns the tool and the canonical file to run.
pub fn resolve(program: &str, home: &Path) -> Result<(Tool, PathBuf), String> {
    use std::os::unix::fs::MetadataExt;
    let tools = [Tool::Opencode, Tool::Antigravity];
    let installed = |t: Tool| -> Vec<PathBuf> { t.installs(home).into_iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)).collect() };
    let refuse = || format!("coool lane wall: {program} is not an installed OpenCode or Antigravity CLI (give `opencode` or `agy`)");
    if !program.contains('/') {
        let t = tools.into_iter().find(|t| t.name() == program).ok_or_else(refuse)?;
        let p = installed(t).into_iter().next().ok_or_else(|| format!("coool lane wall: {program} is not installed where coool looks for it"))?;
        return Ok((t, canonical(&p)));
    }
    if !program.starts_with('/') {
        return Err(refuse());
    }
    let m = std::fs::metadata(program).map_err(|_| refuse())?;
    for t in tools {
        for p in installed(t) {
            if std::fs::metadata(&p).is_ok_and(|n| n.dev() == m.dev() && n.ino() == m.ino()) {
                return Ok((t, canonical(&p)));
            }
        }
    }
    Err(refuse())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub tool: Tool,
    /// `workspace-write`: the folder is writable (else read-only).
    pub write: bool,
    /// The project or worktree, canonical.
    pub dir: String,
    /// The account's home folder, canonical.
    pub home: String,
    /// The lane's own temp folder (its `TMPDIR`), canonical.
    pub tmp: String,
    /// The account's private temp and cache folders (`/private/var/folders/xx/yyyy`), closed to reading.
    pub private: Option<String>,
    /// A worktree's git folders outside the folder (its gitdir and the common `.git`): readable.
    pub git: Vec<String>,
    /// Toolchain folders under the home folder found from `PATH` (readable).
    pub path_tools: Vec<String>,
    /// Files that would otherwise be readable but hold a credential (a repository's settings with a password in a
    /// URL): closed.
    pub hidden: Vec<String>,
    /// The tool may write its own state folders (a lane); a status call writes nothing but its temp folder.
    pub state: bool,
    /// Written nowhere, like the protected names: git's hooks folder when `core.hooksPath` puts it in the project.
    pub protect: Vec<String>,
    /// Folders above the protected paths already in the project ([`project_guards`]): never renamed, removed or
    /// cloned. None: the walk hit its limits, so no folder in the project is.
    pub guarded: Option<Vec<String>>,
    /// No file named like a secret read, linked, cloned or renamed in the project, at any depth (an OpenCode chat, a
    /// command: [`coool_core::chat::walls::secret_file`]), nor in the wall's own temp and state folders.
    pub secret_files: bool,
    /// An OpenCode chat's own wall (the gated `opencode acp` forms only): OpenCode may remove its lock folders. Never
    /// an ordinary lane or helper (a folder removable there is one that can be renamed, contents and all).
    pub acp_locks: bool,
    /// Antigravity's own state folder for this run (canonical; APP_SPEC "Ladder 3.15"): a lane's or status call's in
    /// its temp folder, a chat's in coool's data folder. Readable and writable, and the only agy state it sees.
    pub agy_root: Option<String>,
}

fn under(base: &str, rel: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), rel)
}

fn depth(p: &str) -> usize {
    p.split('/').filter(|c| !c.is_empty()).count()
}

/// A name as a regex in every spelling the volume takes for it (letter case and the letters that fold onto ASCII:
/// the one folding spec, [`coool_core::chat::walls::name_regex`]), its dots literal.
fn cire(n: &str) -> String {
    coool_core::chat::walls::name_regex(n)
}

/// The longest string a profile holds: `sandbox-exec` reads none of 1,024 bytes or more ("Error reading string",
/// macOS 27), with room to spare.
const SB_STRING_MAX: usize = 960;

/// Regexes for `names`, joined with `|` in groups of at most `room` bytes each (so each regex stays readable).
fn packed(names: &[String], room: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        match out.last_mut() {
            Some(l) if l.len() + 1 + n.len() <= room => {
                l.push('|');
                l.push_str(n);
            }
            _ => out.push(n.clone()),
        }
    }
    out
}

/// `p` and, when a symlink makes it another place, that place too.
fn with_target(p: String) -> Vec<String> {
    let c = canonical(Path::new(&p)).to_string_lossy().trim_end_matches('/').to_string();
    if c != p && !c.is_empty() { vec![p, c] } else { vec![p] }
}

impl Spec {
    /// The tool's own folders it may write in.
    pub fn own(&self) -> Vec<String> {
        if !self.state {
            return Vec::new();
        }
        match self.tool {
            Tool::Opencode => OWN.iter().map(|o| under(&self.home, o)).collect(),
            Tool::Antigravity => self.agy_root.iter().cloned().collect(),
            Tool::Command => Vec::new(),
        }
    }
    /// What the lane may not write even inside its own folders.
    pub fn keep(&self) -> Vec<String> {
        match self.tool {
            Tool::Opencode => OWN_KEEP.iter().map(|o| under(&self.home, o)).collect(),
            Tool::Antigravity | Tool::Command => Vec::new(),
        }
    }
    /// Never read nor written, each also where a symlink points.
    pub fn secrets(&self) -> Vec<String> {
        let mut rel: Vec<&str> = SECRETS.to_vec();
        if self.tool == Tool::Antigravity {
            rel.extend(AGY_PERSON);
            rel.extend(OPENCODE_SECRETS);
        }
        if self.tool == Tool::Command {
            rel.extend(COMMAND_SECRETS);
        }
        let mut v: Vec<String> = rel.iter().flat_map(|s| with_target(under(&self.home, s))).collect();
        // The person's own git settings: a filtered copy stands in ([`crate::wallshare::write_git_config`]).
        v.extend(crate::wallshare::git_config_files(&self.home).into_iter().flat_map(with_target));
        v.extend(self.hidden.iter().cloned());
        v.push("/Library/Keychains".into());
        v.sort();
        v.dedup();
        v
    }
    /// Readable though in the home folder.
    pub fn reads(&self) -> Vec<String> {
        let mut v: Vec<String> = [self.dir.clone(), self.tmp.clone()].into_iter().filter(|x| !x.is_empty()).collect();
        v.extend(self.git.iter().cloned());
        v.extend(TOOLCHAINS.iter().map(|t| under(&self.home, t)));
        v.extend(self.path_tools.iter().cloned());
        if self.tool == Tool::Opencode {
            v.extend(OPENCODE_READS.iter().map(|t| under(&self.home, t)));
        }
        if self.tool == Tool::Antigravity {
            v.extend(self.agy_root.iter().cloned());
        }
        v
    }
}

/// The SBPL profile for `s`.
pub fn profile(s: &Spec) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n");
    let home_n = depth(&s.home);
    // Reads.
    p.push_str("\n;; Reads: nothing in the home folder (dot-folders included; its own listing and every name's metadata stay\n;; visible), nor the account's private temp and caches; the project, its git folders, the lane's temp folder, the\n;; toolchains' folders and the tool's own open again.\n");
    if let Some(h) = sub(&s.home) {
        p.push_str(&format!("(deny file-read-data (require-all {h} (regex #\"^{}/\")))\n", levels(home_n)));
    }
    if let Some(x) = s.private.as_deref().and_then(sub) {
        p.push_str(&format!("(deny file-read-data {x})\n"));
    }
    p.push_str("(allow file-read-data\n");
    p.push_str(&join(s.reads().iter().map(|r| sub(r)).collect()));
    p.push_str(")\n");
    // Writes.
    p.push_str("\n;; Writes: nowhere, except these.\n(deny file-write*)\n(allow file-write*\n");
    let mut w: Vec<Option<String>> = vec![sub(&s.tmp)];
    w.extend(s.own().iter().map(|o| sub(o)));
    if s.write {
        w.push(sub(&s.dir));
    }
    for dev in ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/dtracehelper"] {
        w.push(lit(dev));
    }
    w.push(Some(String::from("(regex #\"^/dev/fd/[0-9]+$\")")));
    p.push_str(&join(w));
    p.push_str(")\n");
    let keep = s.keep();
    if !keep.is_empty() {
        p.push_str(";; In the tool's own folders: never what it runs or loads next time.\n(deny file-write*\n");
        p.push_str(&join(keep.iter().map(|k| sub(k)).collect()));
        if let Some(a) = sub(&s.home) {
            let n = levels(home_n);
            // Packages anywhere there; git hooks (but git's samples) in its snapshot repositories.
            p.push_str(&format!("  (require-all {a} (regex #\"^{n}/[.](local/share|local/state|cache)/opencode/(.*/)?node_modules(/|$)\"))\n"));
            p.push_str(&format!("  (require-all {a} (regex #\"^{n}/[.]local/share/opencode/(snapshot|repos)/(.*/)?hooks/[^/]+\") (require-not (regex #\"/hooks/[^/]+[.]sample$\")))\n"));
            p.push_str(")\n");
            // A snapshot repository, its settings and hooks folder: created once by git, never changed, removed or
            // replaced afterwards (a folder moved away and another moved in would bring its own).
            p.push_str(&format!("(deny file-write-data file-write-unlink (require-all {a} (regex #\"^{n}/[.]local/share/opencode/(snapshot|repos)((/[^/]+)?/[^/]+(/(config|commondir|hooks|info|info/attributes))?)?$\")))\n"));
        } else {
            p.push_str(")\n");
        }
    }
    if let (Some(d), Some(dl)) = (sub(&s.dir), lit(&s.dir)) {
        let n = levels(depth(&s.dir));
        let any: Vec<String> = NOTES.iter().map(|x| cire(x)).collect();
        let top: Vec<String> = TOP_NOTES.iter().map(|x| cire(x)).collect();
        p.push_str(";; In the folder, at any depth and in any letter case (the volume ignores case): never git's own files, the\n;; agents' instructions and settings or the hook runners'; never the folder itself replaced.\n(deny file-write*\n");
        p.push_str(&format!("  {dl}\n"));
        // Names packed into regexes the sandbox can read ([`packed`]).
        for group in packed(&any, SB_STRING_MAX.saturating_sub(n.len() + 20)) {
            p.push_str(&format!("  (require-all {d} (regex #\"^{n}(/[^/]+)*/({group})(/|$)\"))\n"));
        }
        for group in packed(&top, SB_STRING_MAX.saturating_sub(n.len() + 20)) {
            p.push_str(&format!("  (require-all {d} (regex #\"^{n}/({group})(/|$)\"))\n"));
        }
        p.push_str(")\n");
        if !s.protect.is_empty() {
            p.push_str(";; Git's hooks folder, moved into the project (core.hooksPath): never written.\n(deny file-write*\n");
            p.push_str(&join(s.protect.iter().map(|x| sub(x)).collect()));
            p.push_str(")\n");
        }
        match &s.guarded {
            Some(g) if !g.is_empty() => {
                p.push_str(";; The folders above the protected paths already here: never renamed, removed or cloned (moved out, changed and\n;; moved back, a folder would bring its protected files with it).\n(deny file-write-unlink file-clone\n");
                p.push_str(&join(g.iter().map(|x| lit(x)).collect()));
                p.push_str(")\n");
            }
            None => p.push_str(&format!(";; The project couldn't be mapped whole: no folder in it renamed, removed or cloned.\n(deny file-write-unlink file-clone (require-all {d} (vnode-type DIRECTORY)))\n")),
            _ => {}
        }
        if !s.write {
            p.push_str(";; Read-only: nothing in the folder.\n");
            p.push_str(&format!("(deny file-write* {d})\n"));
        }
    }
    // (`file-read-data` named too: a rule naming an operation beats one naming its wildcard, whatever their order, so
    // without it the toolchains' `allow file-read-data` above would open `~/.cargo/credentials.toml`.)
    p.push_str("\n;; The person's secrets: neither read nor written.\n(deny file-read* file-read-data file-write*\n");
    let mut sec: Vec<Option<String>> = s.secrets().iter().map(|x| sub(x)).collect();
    if let Some(h) = sub(&s.home) {
        let pre: Vec<String> = SECRET_PREFIXES.iter().map(|x| cire(x)).collect();
        let n = levels(home_n);
        for group in packed(&pre, SB_STRING_MAX.saturating_sub(n.len() + 20)) {
            sec.push(Some(format!("(require-all {h} (regex #\"^{n}/({group})[^/]*(/|$)\"))")));
        }
    }
    p.push_str(&join(sec));
    p.push_str(")\n");
    if s.tool == Tool::Antigravity
        && let Some(r) = s.agy_root.as_deref().and_then(sub)
    {
        // Its own state folder (a chat's is in coool's data folder, closed just above): open again, that folder only.
        let ops = if s.state { "file-read* file-read-data file-write*" } else { "file-read* file-read-data" };
        p.push_str(&format!(";; Antigravity's own state folder for this run (seeded with coool's own login, never the person's).\n(allow {ops} {r})\n"));
        // What it loads at its next start stays as coool left it (its settings: coool checks them before every start
        // and stops a chat whose settings change), in any letter case, and the folders holding it aren't replaced.
        let root = s.agy_root.as_deref().unwrap_or_default();
        let n = levels(depth(root));
        let names: Vec<String> = AGY_LOADS.iter().map(|x| cire(x)).collect();
        p.push_str(";; There, never what it loads next time: its settings, hooks, MCP servers, plugins, skills, rules and notes.\n(deny file-write*\n");
        for group in packed(&names, SB_STRING_MAX.saturating_sub(n.len() + 60)) {
            p.push_str(&format!("  (require-all {r} (regex #\"^{n}/{}/(antigravity-cli/|config/)?({group})(/|$)\"))\n", cire(coool_core::agyhome::GEMINI)));
        }
        p.push_str(")\n");
        let held: Vec<String> = [coool_core::agyhome::GEMINI, coool_core::agyhome::APP_DIR, ".gemini/config"].iter().filter_map(|d| lit(&under(root, d))).collect();
        p.push_str(&format!("(deny file-write-unlink {})\n", held.join(" ")));
    }
    if s.secret_files {
        use coool_core::chat::walls::{ENV_EXAMPLES, SECRET_FILES, SECRET_SUFFIXES};
        let mut names: Vec<String> = SECRET_FILES.iter().map(|x| cire(x)).collect();
        names.extend(SECRET_SUFFIXES.iter().map(|x| format!("[^/]*{}", cire(x))));
        names.push(format!("{}[^/]*", cire(".env")));
        let examples: Vec<String> = ENV_EXAMPLES.iter().map(|x| cire(x)).collect();
        // The project, and every tree a folder from it could be moved into: the wall's temp folder and the tool's own
        // folders (there, not OpenCode's own login file nor its packages).
        let mut trees: Vec<(String, String)> = vec![(s.dir.clone(), String::new()), (s.tmp.clone(), String::new())];
        for o in s.own() {
            let mut extra = String::from(" (require-not (regex #\"/node_modules/\"))");
            if let Some(l) = lit(&under(&s.home, ".local/share/opencode/auth.json")) {
                extra.push_str(&format!(" (require-not {l})"));
            }
            trees.push((o, extra));
        }
        // Reading: public certificate bundles are no secrets (`walls::public_cert`: pip's `certifi/cacert.pem`, `*.pem`
        // in installed packages). Renaming, linking and cloning: every secret name, those too.
        let header = [
            ("file-read-data", "\n;; In the project, the wall's temp folder and the tool's own folders, at any depth: no file named like a secret read\n;; (`.env.example` and the like, and public certificate bundles, stay readable),\n", true),
            ("file-write-unlink file-clone file-link", ";; nor linked, cloned or renamed to read it under another name.\n", false),
        ];
        for (ops, note, read) in header {
            p.push_str(note);
            p.push_str(&format!("(deny {ops}\n"));
            for (t, extra) in trees.iter().filter(|(t, _)| !t.is_empty()) {
                let Some(d) = sub(t) else { continue };
                let n = levels(depth(t));
                // Only a command's wall (pip runs there), only in the project, where every file already named so
                // outside a `certifi` folder has its folders guarded (`walls::discover`): never in the temp or the
                // tool's own folders, from which a folder could be moved in under a `certifi` one.
                let public: String = if read && s.tool == Tool::Command && *t == s.dir { coool_core::chat::walls::public_cert_regexes(&n).iter().map(|r| format!(" (require-not (regex #\"{r}\"))")).collect() } else { String::new() };
                for group in packed(&names, SB_STRING_MAX.saturating_sub(n.len() + 20)) {
                    p.push_str(&format!("  (require-all {d} (regex #\"^{n}(/[^/]+)*/({group})$\") (require-not (regex #\"/({})$\")){extra}{public})\n", examples.join("|")));
                }
            }
            p.push_str(")\n");
        }
    }
    p.push_str("\n;; No terminal: neither the lane's nor any other.\n(deny file-read* file-write* file-ioctl (regex #\"^/dev/(tty|ttys[0-9]+|ttyp[0-9a-f]|pty[p-w][0-9a-f]|ptmx)$\"))\n");
    p.push_str("\n;; Reaching other programs and the person's apps and session.\n(deny lsopen)\n(deny appleevent-send)\n(deny job-creation)\n(deny process-exec (literal \"/bin/launchctl\") (literal \"/usr/bin/osascript\") (literal \"/usr/bin/open\"))\n(deny process-exec* (literal \"/usr/bin/security\"))\n(deny signal)\n(allow signal (target same-sandbox))\n");
    p.push_str(crate::wallshare::PROCESSES);
    p.push_str(crate::wallshare::PREFS);
    p.push_str(&crate::wallshare::tree_moves(Some(&s.dir)));
    if s.tool == Tool::Opencode
        && s.state
        && s.acp_locks
        && let Some(h) = sub(&s.home)
    {
        // OpenCode 1.19 takes its locks as `<hash>.lock` and `<hash>.lock.breaker` folders it removes again; refused, its MCP servers
        // never connect (each waits on the lock, 30 s, then fails). Only those folders, only there, only in an OpenCode
        // chat's own wall (OpenCode has no shell in a chat to prepare one; an ordinary lane's `opencode run` has its
        // own tools and so never gets this).
        p.push_str(&format!(";; OpenCode's lock folders: removed again by OpenCode.\n(allow file-write-unlink (require-all {h} (vnode-type DIRECTORY) (regex #\"^{}/[.]local/state/opencode/locks/[^/]+[.]lock([.]breaker)?$\")))\n", levels(home_n)));
    }
    p.push_str(";; No keychain or credential service (no lane reads a keychain item, Antigravity's login included: coool's own is in its\n;; state folder). trustd stays: certificate checks (agy's and git's TLS) need it, and it serves no keychain item.\n(deny mach-lookup\n  (global-name \"com.apple.pasteboard.1\")\n");
    for m in KEYCHAIN_SERVICES {
        p.push_str(&format!("  (global-name \"{m}\")\n"));
    }
    p.push_str(")\n");
    p.push_str(";; Unix sockets: only the system resolver's and the lane's own (no tmux, Docker, SSH or GPG agents).\n(deny network-outbound (remote unix-socket))\n(allow network-outbound\n  (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\"))\n");
    if let Some(t) = sub(&s.tmp) {
        p.push_str(&format!("  (remote unix-socket {t})\n"));
    }
    p.push_str(")\n");
    p
}

/// The account's home folder, from the password database (never `$HOME`, which the caller sets).
pub fn real_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: getpwuid_r fills `pwd` with pointers into `buf`, which outlives their use here.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 16384];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        let r = libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut out);
        if r != 0 || out.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        let d = std::ffi::CStr::from_ptr(pwd.pw_dir).to_bytes();
        (!d.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(d)))
    }
}

/// The account's own temp folder (`/private/var/folders/xx/yyyy/T`), from the system (never `$TMPDIR`).
#[cfg(target_os = "macos")]
pub fn user_temp() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 1024];
    // SAFETY: confstr writes at most `buf.len()` bytes, NUL-terminated.
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let s = std::ffi::CStr::from_bytes_until_nul(&buf).ok()?.to_bytes();
    let p = canonical(Path::new(std::ffi::OsStr::from_bytes(s)));
    p.starts_with("/private/var/folders").then_some(p)
}
#[cfg(not(target_os = "macos"))]
pub fn user_temp() -> Option<PathBuf> {
    None
}

/// The account's private temp and cache folders (the parent of [`user_temp`]).
fn private_root() -> Option<String> {
    user_temp().and_then(|t| t.parent().map(|p| p.to_string_lossy().into_owned()))
}

const LANE_TMP: &str = "coool-lane-";

/// The leases this process holds on its lanes' temp folders (each released with [`release_lane_temp`], or kept by the
/// run it is passed on to: [`pass_lease_on`]).
static LEASES: std::sync::Mutex<Vec<(PathBuf, coool_core::agyhome::Lease)>> = std::sync::Mutex::new(Vec::new());

/// A lane temp folder's lease file: beside it in the account's temp folder (`<folder>.lease`), out of its wall's reach.
fn lane_lease_path(tmp: &Path) -> PathBuf {
    let mut p = tmp.as_os_str().to_owned();
    p.push(".lease");
    PathBuf::from(p)
}

/// Sweeps the lanes' temp folders nobody holds (their run is gone: crashed, killed, or older coool) in the account's
/// temp folder `t`, with their lease files. Never one whose lease is held, nor one made in the last `grace` (between
/// its making and its lease). Returns how many went.
pub fn sweep_lanes_in(t: &Path, grace: std::time::Duration) -> usize {
    let Ok(rd) = std::fs::read_dir(t) else { return 0 };
    let recent = std::time::SystemTime::now() - grace;
    let mut gone = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(LANE_TMP) || name.ends_with(".lease") {
            continue;
        }
        let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
        if !m.is_dir() || m.modified().is_ok_and(|x| x > recent) || coool_core::agyhome::leased(&lane_lease_path(&e.path())) {
            continue;
        }
        if std::fs::remove_dir_all(e.path()).is_ok() {
            let _ = std::fs::remove_file(lane_lease_path(&e.path()));
            gone += 1;
        }
    }
    gone
}

/// At coool's start: abandoned lane temp folders go (see [`sweep_lanes_in`]).
pub fn sweep_lanes() -> usize {
    user_temp().map(|t| sweep_lanes_in(&t, std::time::Duration::from_secs(600))).unwrap_or(0)
}

/// The lease on `tmp` (a lane temp folder of this process): released, and the folder removed.
pub fn release_lane_temp(tmp: &Path) {
    let _ = std::fs::remove_dir_all(tmp);
    let mut l = LEASES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = l.iter().position(|(p, _)| p == tmp) {
        l.remove(i);
        let _ = std::fs::remove_file(lane_lease_path(tmp));
    }
}

/// The lease on `tmp` passed on to the programs this process starts next (its descriptor kept open across exec), so
/// it is held as long as the run lives, even when this wall process is gone.
pub fn pass_lease_on(tmp: &Path) {
    use std::os::fd::AsRawFd;
    let l = LEASES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, lease)) = l.iter().find(|(p, _)| p == tmp) {
        let fd = lease.0.as_raw_fd();
        // SAFETY: clears close-on-exec on a descriptor this process owns.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::fcntl(fd, libc::F_GETFD) & !libc::FD_CLOEXEC) };
    }
}

/// A fresh private temp folder for one lane, in the account's temp folder (mode 700), leased while its run lives
/// ([`LEASES`]). Abandoned ones (no lease held) go.
pub fn lane_temp() -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let t = user_temp().ok_or("coool lane wall: no temp folder for this account")?;
    sweep_lanes_in(&t, std::time::Duration::from_secs(2 * 86400));
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    // And a count: two in one process within the clock's tick (the sandbox Mac's is coarse) get two names.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = t.join(format!("{LANE_TMP}{}-{nanos}-{n}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&d).map_err(|e| format!("coool lane wall: can't make the lane's temp folder: {e}"))?;
    let d = canonical(&d);
    let lease = coool_core::agyhome::take_lease(&lane_lease_path(&d), false).map_err(|e| format!("coool lane wall: {e}"))?;
    LEASES.lock().unwrap_or_else(|e| e.into_inner()).push((d.clone(), lease));
    Ok(d)
}

/// Whether an environment variable may reach a project's setup commands (projectfile.rs): not one that can carry a
/// secret or reach the person's session. The lane itself gets only [`lane_env`]'s allowlist.
pub fn env_ok(k: &str) -> bool {
    let u = k.to_ascii_uppercase();
    let secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "COOKIE", "AUTH"].iter().any(|w| u.contains(w));
    let session = u == "SSH_AUTH_SOCK" || u == "GPG_AGENT_INFO" || ["AWS_", "AZURE_", "GOOGLE_", "GCLOUD_", "GH_", "GITHUB_", "COOOL_", "ANTHROPIC_", "OPENAI_", "CLAUDE"].iter().any(|p| u.starts_with(p));
    !secret && !session
}

/// The variables a lane gets from its caller, by name; everything else is dropped.
pub const ENV_KEEP: &[&str] = &[
    "PATH", "USER", "LOGNAME", "SHELL", "LANG", "LANGUAGE", "TERM", "COLORTERM", "NO_COLOR", "TZ", "__CF_USER_TEXT_ENCODING", "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS", "REQUESTS_CA_BUNDLE",
    "CARGO_HOME", "RUSTUP_HOME", "GOPATH", "GOROOT", "JAVA_HOME", "ANDROID_HOME", "ANDROID_SDK_ROOT", "NVM_DIR", "PNPM_HOME", "BUN_INSTALL", "VOLTA_HOME", "PYENV_ROOT", "DEVELOPER_DIR",
];
/// Proxies pass only without a user or password in them.
pub const ENV_PROXY: &[&str] = &["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy"];

/// The lane's environment: the allowlisted variables from `parent`, `HOME` the account's real home (Antigravity: its
/// own state folder, APP_SPEC "Ladder 3.15": agy keeps its login and state in `$HOME/.gemini`) and `TMPDIR` the lane's
/// own temp folder, whatever the caller said.
pub fn lane_env(parent: impl Iterator<Item = (OsString, OsString)>, s: &Spec) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = parent
        .filter(|(k, v)| {
            let k = k.to_string_lossy();
            ENV_KEEP.contains(&k.as_ref()) || k.starts_with("LC_") || (ENV_PROXY.contains(&k.as_ref()) && !v.to_string_lossy().contains('@'))
        })
        .map(|(k, v)| if k == "PATH" { (k, lane_path(&v, s)) } else { (k, v) })
        .collect();
    if !out.iter().any(|(k, _)| k == "PATH") {
        out.push(("PATH".into(), SYSTEM_PATH.join(":").into()));
    }
    let home = if s.tool == Tool::Antigravity { s.agy_root.clone().unwrap_or_else(|| s.tmp.clone()) } else { s.home.clone() };
    out.push(("HOME".into(), home.into()));
    out.push(("TMPDIR".into(), format!("{}/", s.tmp).into()));
    out.push(("GIT_CONFIG_GLOBAL".into(), format!("{}/{GIT_SETTINGS}", s.tmp).into()));
    if s.tool == Tool::Antigravity {
        // Its token in its state folder's file, never the Keychain (which the wall closes anyway).
        out.push((coool_core::agyhome::FORCE_FILE_ENV.into(), "1".into()));
    }
    out
}

/// The system's own program folders, first on every lane's `PATH`.
pub const SYSTEM_PATH: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
/// The filtered copy of the person's git settings, in the lane's temp folder.
pub const GIT_SETTINGS: &str = "gitconfig";

/// A lane's `PATH`: the system's folders first, then the caller's absolute folders that are not where the lane can
/// write (the project, its temp folder, the tool's own folders): a program the lane planted is never found by name.
pub fn lane_path(path: &std::ffi::OsStr, s: &Spec) -> OsString {
    let mut writable: Vec<String> = vec![s.tmp.clone()];
    if !s.dir.is_empty() {
        writable.push(s.dir.clone());
    }
    writable.extend(s.own());
    let mut v: Vec<PathBuf> = SYSTEM_PATH.iter().map(PathBuf::from).collect();
    for d in std::env::split_paths(path) {
        if !d.is_absolute() || v.contains(&d) {
            continue;
        }
        let c = canonical(&d).to_string_lossy().into_owned();
        if writable.iter().any(|w| inside(&c, w)) {
            continue;
        }
        v.push(d);
    }
    std::env::join_paths(v).unwrap_or_else(|_| SYSTEM_PATH.join(":").into())
}

/// What the wrapper runs.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub cwd: PathBuf,
    /// `sandbox-exec`'s arguments: the profile, then the program and its arguments.
    pub args: Vec<OsString>,
    pub spec: Spec,
    /// An OpenCode chat's ACP server (its port): stdin is the caller's pipe and the environment [`acp_env`]'s.
    pub acp: Option<u16>,
    /// An Antigravity chat (`agy acp`, APP_SPEC "Ladder 3.11"): stdin is the caller's pipe, the environment the lane's.
    pub agy_acp: bool,
    /// An Antigravity run that needs coool's own login (all but `agy --version`): refused without it, never another.
    pub agy_login: bool,
}

fn inside(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{}/", b.trim_end_matches('/')))
}

/// A worktree's git folders outside it (`.git` is a file naming its gitdir; that names the common `.git`), when they
/// are plainly git folders.
fn git_dirs(dir: &str) -> Vec<String> {
    let f = Path::new(dir).join(".git");
    let Ok(text) = std::fs::read_to_string(&f) else {
        return Vec::new();
    };
    let Some(g) = text.lines().next().and_then(|l| l.strip_prefix("gitdir:")).map(str::trim) else {
        return Vec::new();
    };
    let gd = canonical(&Path::new(dir).join(g));
    let common = std::fs::read_to_string(gd.join("commondir")).map(|c| canonical(&gd.join(c.trim()))).unwrap_or_else(|_| gd.clone());
    let is_git = common.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".git"));
    if !is_git || !gd.starts_with(&common) {
        return Vec::new();
    }
    let (gd, common) = (gd.to_string_lossy().into_owned(), common.to_string_lossy().into_owned());
    if inside(&gd, dir) { Vec::new() } else { vec![common] }
}

/// A worktree's own gitdir (`.git` is a file naming it), when there is one.
fn worktree_gitdir(dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(Path::new(dir).join(".git")).ok()?;
    let g = text.lines().next()?.strip_prefix("gitdir:")?.trim().to_string();
    Some(canonical(&Path::new(dir).join(g)).to_string_lossy().into_owned())
}

/// The wrapper's folder, checked: canonical, a project (see the module's notes), and writable into a profile. Returns
/// the folder, the home folder and the temp folder, canonical.
fn project_dir(raw: &str, home: &Path, tmp: &Path) -> Result<(String, String, String), String> {
    let d = Path::new(raw);
    if !d.is_absolute() || !d.is_dir() {
        return Err(format!("coool lane wall: {raw} is not a folder (give an absolute path that exists)"));
    }
    let dir = canonical(d).to_string_lossy().trim_end_matches('/').to_string();
    let home_s = canonical(home).to_string_lossy().trim_end_matches('/').to_string();
    let tmp_s = canonical(tmp).to_string_lossy().trim_end_matches('/').to_string();
    if sb_str(&dir).is_none() || sb_str(&home_s).is_none() || sb_str(&tmp_s).is_none() || home_s.is_empty() || depth(&tmp_s) < 3 {
        return Err("coool lane wall: the folder's path can't be written into the sandbox profile".into());
    }
    let refuse = |why: &str| -> Result<(String, String, String), String> { Err(format!("coool lane wall: refusing {dir}: {why}; give the project or worktree")) };
    if dir.is_empty() || inside(&home_s, &dir) {
        return refuse("it is the home folder or above it");
    }
    let comps: Vec<String> = dir.split('/').filter(|c| !c.is_empty()).map(|c| c.to_ascii_lowercase()).collect();
    if comps.iter().any(|c| c == ".git" || c.ends_with(".app")) {
        return refuse("it is inside a .git folder or an app");
    }
    if inside(&dir, &home_s) {
        let rel: Vec<String> = dir[home_s.len() + 1..].split('/').map(str::to_ascii_lowercase).collect();
        if ["library", "applications", "bin"].contains(&rel[0].as_str()) {
            return refuse("it is in the home folder's Library, apps or programs");
        }
        // No dot-folder on the way (settings and tools' folders), but Claude Code's own worktrees (`.claude/worktrees/<x>`
        // inside a project).
        let dotted = rel.iter().enumerate().any(|(i, c)| c.starts_with('.') && !(i > 0 && c == ".claude" && rel.get(i + 1).is_some_and(|n| n == "worktrees") && rel.len() > i + 2));
        if dotted {
            return refuse("it is in a dot-folder (settings or a tool's folder)");
        }
    } else if !(inside(&dir, "/private/tmp") || inside(&dir, "/private/var/folders") || (dir.starts_with("/Volumes/") && depth(&dir) >= 3)) {
        return refuse("a lane runs on a project in the home folder, on another volume or in a temp folder");
    }
    // Never over other runs' private folders (APP_SPEC "Ladder 3.15"): not the account's temp folder or above it
    // (every lane's temp and state folder is in it), nor inside a lane's or this run's own temp folder.
    if let Some(why) = over_runs(&dir, &tmp_s, user_temp().map(|t| t.to_string_lossy().into_owned()).as_deref()) {
        return refuse(why);
    }
    Ok((dir, home_s, tmp_s))
}

/// Why the project `dir` would reach other runs' private folders, if it would: `t` the account's temp folder (all
/// lanes' temp and state folders are `<t>/coool-lane-*`), `tmp` this run's own. Each canonical.
fn over_runs(dir: &str, tmp: &str, t: Option<&str>) -> Option<&'static str> {
    let mut temps: Vec<&str> = vec![tmp.rsplit_once('/').map(|x| x.0).unwrap_or(tmp)];
    temps.extend(t);
    for t in temps.into_iter().filter(|t| depth(t) >= 2) {
        if inside(t, dir) {
            return Some("it holds the account's temp folder, where every run keeps its private folders");
        }
        if let Some(rest) = dir.strip_prefix(&format!("{t}/"))
            && rest.split('/').next().is_some_and(|c| c.starts_with(LANE_TMP))
        {
            return Some("it is inside a run's private temp folder");
        }
    }
    inside(dir, tmp).then_some("it is inside this run's own temp folder")
}

/// Reads the wrapper's arguments (after the flag): `<read-only|workspace-write> <dir> [--] <program> <args…>`, for
/// the account whose home is `home`, with `tmp` the lane's own temp folder. Refuses a folder that isn't a project
/// (see the module's notes), a program that isn't an installed lane CLI, and arguments that aren't a lane's.
pub fn plan(args: &[String], home: &Path, tmp: &Path) -> Result<Plan, String> {
    let usage = || format!("usage: coool {FLAG} <read-only|workspace-write> <dir> [--] <opencode|agy> <args…>");
    let write = match args.first().map(String::as_str) {
        Some("read-only") => false,
        Some("workspace-write") => true,
        _ => return Err(usage()),
    };
    let raw = args.get(1).ok_or_else(usage)?;
    let mut rest = &args[2.min(args.len())..];
    // An Antigravity build chat's `run` server port (APP_SPEC "Ladder 3.11"): the one chat port its wall lets it reach.
    let mut run_port: Option<u16> = None;
    if rest.first().is_some_and(|a| a == "--agy-run-port") {
        let p: u16 = rest.get(1).and_then(|p| p.parse().ok()).filter(|p| coool_core::chat::walls::chat_ports().contains(p)).ok_or("coool lane wall: --agy-run-port takes one of coool's chat ports")?;
        run_port = Some(p);
        rest = &rest[2..];
    }
    if rest.first().is_some_and(|a| a == "--") {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        return Err(usage());
    }
    let (dir, home_s, tmp_s) = project_dir(raw, home, tmp)?;
    let (tool, program) = resolve(&rest[0], Path::new(&home_s))?;
    let git = git_dirs(&dir);
    let mut repo_git = git.clone();
    repo_git.push(format!("{dir}/.git"));
    if let Some(gd) = worktree_gitdir(&dir) {
        repo_git.push(gd);
    }
    // Only dot-folders' toolchains (`~/.hermes/node`): a `bin` in a plain folder would open the folder above it.
    let path_tools: Vec<String> = crate::setupwall::path_tools(&std::env::var_os("PATH").unwrap_or_default(), &home_s).into_iter().filter(|t| t.get(home_s.len() + 1..).is_some_and(|r| r.starts_with('.'))).collect();
    let acp = tool == Tool::Opencode && rest.get(1).is_some_and(|a| a == "acp");
    let agy_acp = tool == Tool::Antigravity && rest.get(1).is_some_and(|a| a == "acp");
    // Antigravity's own state folder (APP_SPEC "Ladder 3.15"): a chat's, exactly as coool names it in its data folder;
    // a lane's, in its own fresh temp folder (the caller names none).
    let agy_root = match tool {
        Tool::Antigravity if agy_acp => Some(agy_acp_args(&rest[1..], &home_s)?),
        Tool::Antigravity => Some(format!("{tmp_s}/{AGY_RUN_DIR}")),
        _ => None,
    };
    if agy_root.as_deref().is_some_and(|r| sub(r).is_none()) {
        return Err("coool lane wall: Antigravity's state folder can't be written into the sandbox profile".into());
    }
    let agy_login = tool == Tool::Antigravity && !matches!(rest.get(1..).unwrap_or_default(), [v] if v == "--version");
    let mut spec = Spec { tool, write, dir: dir.clone(), home: home_s, tmp: tmp_s, private: private_root(), git, path_tools, hidden: Vec::new(), state: true, protect: Vec::new(), guarded: Some(Vec::new()), secret_files: false, acp_locks: false, agy_root };
    if spec.secrets().iter().any(|s| inside(&dir, s) || inside(s, &dir)) {
        return Err(format!("coool lane wall: refusing {dir}: it is, holds or sits in a folder a lane may never touch; give the project or worktree"));
    }
    if agy_acp {
        if let Some(f) = agy_project_customizations(&dir) {
            return Err(format!("coool lane wall: refusing an Antigravity chat in {dir}: it holds {f}, which Antigravity loads by itself (hooks, plugins, MCP servers); remove it or chat with another agent"));
        }
    }
    if run_port.is_some() && !(agy_acp && write) {
        return Err("coool lane wall: --agy-run-port is for an Antigravity build chat only".into());
    }
    let acp = acp || agy_acp;
    // An OpenCode chat's wall maps the project (nested repositories' settings and hooks, the folders to guard);
    // an ordinary lane screens the repository's own settings only.
    let guards = if acp { Some(project_guards(&dir)?) } else { None };
    if let Some(g) = &guards {
        repo_git.extend(g.git_dirs.iter().cloned());
    }
    let mut hidden = crate::wallshare::repo_configs_with_secrets(&repo_git);
    for h in &hidden {
        eprintln!("coool lane wall: {h} holds a credential (or couldn't be read), so the lane can't read it (git won't work in the lane)");
    }
    if let Some(g) = &guards {
        hidden.extend(g.sealed.iter().cloned());
    }
    hidden.sort();
    hidden.dedup();
    spec.hidden = hidden;
    // An OpenCode chat's ACP server (CHAT_SPEC "OpenCode chats"): its own form, read-only (plan) or workspace-write
    // (build: the project writable but its protected names, the lane profile's rules; OpenCode's edits asked about).
    if let Some(g) = guards.as_ref().filter(|_| agy_acp) {
        // An Antigravity chat (APP_SPEC "Ladder 3.11"): the Antigravity lane profile (its own state folder), no
        // secret-named file in the project read; a build chat's wall also keeps git's hooks folder and the folders
        // above the protected paths; then no program but agy.
        spec.secret_files = true;
        if write {
            if let Some(why) = &g.unknown {
                return Err(format!("coool lane wall: {}", unknown_repos(&dir, why)));
            }
            (spec.protect, spec.guarded) = (g.protect.clone(), g.guarded.clone());
        }
        coool_core::chat::walls::single_link(&program, "Antigravity's program").map_err(|e| format!("coool lane wall: refusing an Antigravity chat: {e}"))?;
        if let Some(t) = program_writable(&spec, &program) {
            return Err(format!("coool lane wall: refusing an Antigravity chat: its program ({}) is in {t}, which a chat's wall can write (a chat could change it, and the next agy would run it outside every wall)", program.display()));
        }
        let mut prof = profile(&spec);
        prof.push_str(&agy_acp_rules(&program)?);
        prof.push_str(&agy_port_rules(run_port));
        let gemini = coool_core::agyhome::gemini_dir(Path::new(spec.agy_root.as_deref().unwrap_or_default()));
        let a: Vec<OsString> = vec!["-p".into(), prof.into(), program.into(), "acp".into(), coool_core::agyhome::STATE_FLAG.into(), gemini.into()];
        return Ok(Plan { cwd: PathBuf::from(&dir), args: a, spec, acp: None, agy_acp: true, agy_login: true });
    }
    if let Some(g) = guards {
        let port = opencode_acp_args(&rest[1..], &dir)?;
        // No secret-named file in the project read; a build chat's wall also keeps git's hooks folder and the folders
        // above the protected paths. OpenCode may remove its lock folders (this form only).
        spec.secret_files = true;
        spec.acp_locks = true;
        coool_core::chat::walls::single_link(&program, "OpenCode's program").map_err(|e| format!("coool lane wall: refusing an OpenCode chat: {e}"))?;
        if let Some(t) = program_writable(&spec, &program) {
            return Err(format!("coool lane wall: refusing an OpenCode chat: its program ({}) is in {t}, which a chat's wall can write (a chat could change it, and the next opencode would run it outside every wall)", program.display()));
        }
        if write {
            if let Some(why) = &g.unknown {
                return Err(format!("coool lane wall: {}", unknown_repos(&dir, why)));
            }
            (spec.protect, spec.guarded) = (g.protect, g.guarded);
        }
        let mut prof = profile(&spec);
        prof.push_str(&acp_rules(port));
        prof.push_str(&acp_reads(&spec.home, &program.to_string_lossy()));
        let mut a: Vec<OsString> = vec!["-p".into(), prof.into(), program.into()];
        // Its arguments as the wall checked them (the canonical folder, the parsed port), never the caller's spelling.
        a.extend(["acp".to_string(), "--cwd".into(), dir.clone(), "--port".into(), port.to_string()].into_iter().map(OsString::from));
        return Ok(Plan { cwd: PathBuf::from(&dir), args: a, spec, acp: Some(port), agy_acp: false, agy_login: false });
    }
    let mut a: Vec<OsString> = vec!["-p".into(), profile(&spec).into(), program.into()];
    match tool {
        Tool::Antigravity => a.extend(agy_lane_argv(&agy_args(&rest[1..])?, true).into_iter().map(OsString::from)),
        Tool::Opencode => a.extend(opencode_args(&rest[1..], &dir)?.into_iter().map(OsString::from)),
        Tool::Command => return Err("coool lane wall: a command runs through the command wall, not a lane".into()),
    }
    Ok(Plan { cwd: PathBuf::from(&dir), args: a, spec, acp: None, agy_acp: false, agy_login })
}

/// An Antigravity chat's ACP server, or refused: exactly `acp --gemini-dir <its state folder>/.gemini` (it takes its
/// folder from the protocol's `session/new` and talks over stdio), the state folder exactly as coool names a chat's
/// (`<home>/Library/Application Support/coool/agy/chats/<32 hex digits>`, [`coool_core::agyhome::chat_root`]). No
/// other flag: no `--dangerously-skip-permissions`, `--sandbox`, `--add-dir`, `--app-data-dir`, `--ide-mcp-port`,
/// `--process-per-session`, `--login`, no `=` forms, no `--`. Returns the state folder.
pub fn agy_acp_args(args: &[String], home: &str) -> Result<String, String> {
    match args {
        [a, f, g] if a == "acp" && f == coool_core::agyhome::STATE_FLAG => match coool_core::agyhome::chat_id_of(Path::new(home), g).and_then(|id| coool_core::agyhome::chat_root(Path::new(home), &id)) {
            Some(root) => Ok(root.to_string_lossy().into_owned()),
            None => Err(format!("coool lane wall: an Antigravity chat's state folder is coool's own (in its data folder): {g} is not one")),
        },
        _ => Err(format!("coool lane wall: an Antigravity chat runs `agy acp --gemini-dir <its state folder in coool's data folder>` and nothing else: {} is not allowed", args.join(" "))),
    }
}

/// An Antigravity lane's or status call's command line after the program: (a lane: `settings`) its no-commands rule
/// first, then the checked arguments. Its state folder is its `HOME` ([`lane_env`]: agy's top level takes no
/// `--gemini-dir`).
pub fn agy_lane_argv(args: &[String], settings: bool) -> Vec<String> {
    let mut a = Vec::new();
    if settings {
        // Its no-commands rule first, before anything else it reads.
        a.extend(["--settings".to_string(), AGY_SETTINGS.to_string()]);
    }
    a.extend(args.iter().cloned());
    a
}

/// The first of what Antigravity loads from a project by itself (`coool_core::chat::agy_customizations`: its hooks,
/// plugins and MCP settings under `.agents` or `_agents`) present in `dir` (any kind of entry, a link included), or
/// None. Both folders are protected names ([`NOTES`]), so no chat or lane writes them later; this is for what was
/// there before. (Its skills, rules and workflows are instructions, read as text.)
pub fn agy_project_customizations(dir: &str) -> Option<String> {
    coool_core::chat::agy_customizations().into_iter().find(|f| std::fs::symlink_metadata(Path::new(dir).join(f)).is_ok())
}

/// The tree a chat's wall can write (the project, whatever the mode; the lane's temp folder; the tool's own state
/// folders, and agy's whole `~/.gemini/antigravity-cli`) that holds the chat's `program` (canonical), or the folder
/// of the copy coool found, or any folder above either: by device and inode, so no link or letter case hides it.
/// None: the program is out of every chat's reach.
pub fn program_writable(s: &Spec, program: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let mut trees: Vec<String> = vec![s.dir.clone(), s.tmp.clone()];
    trees.extend(Spec { state: true, ..s.clone() }.own());
    trees.extend(Spec { state: true, tool: Tool::Opencode, ..s.clone() }.own());
    trees.extend(Spec { state: true, tool: Tool::Antigravity, ..s.clone() }.own());
    // Every Antigravity chat's state folder (coool's data folder: a chat writes its own).
    trees.push(coool_core::agyhome::chats_dir(Path::new(&s.home)).to_string_lossy().into_owned());
    let ids: Vec<(String, (u64, u64))> = trees.into_iter().filter_map(|t| std::fs::metadata(&t).ok().map(|m| (t, (m.dev(), m.ino())))).collect();
    let found = s.tool.installs(Path::new(&s.home)).into_iter().find(|p| std::fs::symlink_metadata(p).is_ok());
    let parent = found.and_then(|f| f.parent().map(Path::to_path_buf));
    let starts: Vec<PathBuf> = std::iter::once(program.to_path_buf()).chain(parent.iter().flat_map(|d| [d.clone(), canonical(d)])).collect();
    for start in starts {
        let mut a = Some(start.as_path());
        while let Some(p) = a {
            if let Ok(m) = std::fs::metadata(p)
                && let Some((t, _)) = ids.iter().find(|(_, id)| *id == (m.dev(), m.ino()))
            {
                return Some(t.clone());
            }
            a = p.parent();
        }
    }
    None
}

/// An Antigravity chat may connect to none of coool's chat ports (every chat's `run` server and OpenCode server,
/// at any address) but, in build, its own `run` server's (`run_port`, at 127.0.0.1 / ::1); it listens on none of them.
pub fn agy_port_rules(run_port: Option<u16>) -> String {
    let mut s = String::from("
;; An Antigravity chat: no chat's servers on coool's chat ports but its own run server's.
");
    for p in coool_core::chat::walls::chat_ports() {
        s.push_str(&format!("(deny network-outbound (remote ip \"*:{p}\"))\n"));
    }
    if let Some(p) = run_port {
        s.push_str(&format!("(allow network-outbound (remote ip \"localhost:{p}\"))\n"));
    }
    s
}

/// What an Antigravity chat's wall adds to the Antigravity lane profile (APP_SPEC "Ladder 3.11"):
/// - no program starts but agy itself (`program`, canonical; never `/usr/bin/security`: its login is coool's own, in
///   its state folder). So its own shell tool, its hooks and any MCP server it would start run nothing:
///   no `/bin/sh`, no `python3`, no `curl`, no other program of any kind. (`agy acp` takes no settings on its command
///   line and its permission rules can't be set over ACP, so this, not its configuration, is what keeps its shell
///   harmless.) A stand-in `agy` that is a `#!/bin/zsh` script may have zsh as its interpreter; nothing else can.
/// - listening only for its own engine, never on coool's chat ports (it talks to coool over stdio).
pub fn agy_acp_rules(program: &Path) -> Result<String, String> {
    let prog = lit(&program.to_string_lossy()).ok_or("coool lane wall: Antigravity's program path can't be written into the sandbox profile")?;
    let mut s = format!("\n;; An Antigravity chat: no program but agy itself, so its shell, hooks and MCP servers start nothing.\n(deny process-exec*)\n(allow process-exec* {prog})\n");
    let mut head = [0u8; 11];
    let script = std::fs::File::open(program).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).is_ok_and(|n| n == 11 && &head == b"#!/bin/zsh\n");
    if script {
        s.push_str(";; (A stand-in agy: a zsh script, zsh its interpreter only.)\n(allow process-exec-interpreter (literal \"/bin/zsh\"))\n");
    }
    // Its own engine is a server on two free ports of 127.0.0.1 (agy picks them), which asks for a key only agy has
    // (from 1.6.7: [`agy_new_enough`]). `localhost` here is any local address (see [`acp_rules`]).
    s.push_str(";; Its own engine listens on this Mac, on none of coool's chat ports.\n(deny network-bind)\n(allow network-bind (local ip \"localhost:*\"))\n(deny network-inbound)\n(allow network-inbound (local ip \"localhost:*\"))\n");
    for p in coool_core::chat::walls::chat_ports() {
        s.push_str(&format!("(deny network-bind (local ip \"*:{p}\"))\n"));
    }
    Ok(s)
}

/// OpenCode's ACP server for a coool chat, or refused: exactly `acp --cwd <the folder> --port <n>` (the folder as the
/// wall's, canonical; `n` from 1024 to 65535, so the wall knows the one port it may listen on). No other flag: no
/// `--hostname` (127.0.0.1 is its default), `--mdns`, `--cors`, `--print-logs`, `=` forms or `--`. Returns the port.
pub fn opencode_acp_args(args: &[String], dir: &str) -> Result<u16, String> {
    let v: Vec<&str> = args.iter().map(String::as_str).collect();
    let bad = |why: String| Err(format!("coool lane wall: an OpenCode chat runs `opencode acp --cwd \"<dir>\" --port <n>`: {why}"));
    let ["acp", c, given, p, port] = v.as_slice() else {
        return bad("it takes --cwd <dir> --port <n>, in that order, and nothing else".into());
    };
    if *c != "--cwd" || *p != "--port" {
        return bad("it takes --cwd <dir> --port <n>, in that order".into());
    }
    let dir_ok = Path::new(given).is_absolute() && canonical(Path::new(given)).to_string_lossy().trim_end_matches('/') == dir;
    let n = port.parse::<u16>().ok().filter(|n| *n >= 1024 && port.chars().all(|c| c.is_ascii_digit()) && !port.starts_with('0'));
    match (dir_ok, n) {
        (true, Some(n)) => Ok(n),
        _ => bad(format!("--cwd {given} --port {port} is not allowed")),
    }
}

/// What an OpenCode chat's wall adds to the lane profile: it may listen on `port` only (its internal HTTP server) and
/// take connections there only. The sandbox can't tell addresses apart here (`localhost` in these rules matches any
/// local address, 0.0.0.0 included, checked on macOS 27): what keeps it on 127.0.0.1 is OpenCode's default and the
/// form (no `--hostname` or `--mdns`), with neither the person's settings nor the project's read ([`acp_env`]).
pub fn acp_rules(port: u16) -> String {
    format!(
        "\n;; An OpenCode chat's own server: listening on port {port} only (127.0.0.1, OpenCode's default).\n(deny network-bind)\n(allow network-bind (local ip \"localhost:{port}\"))\n(deny network-inbound)\n(allow network-inbound (local ip \"localhost:{port}\"))\n"
    )
}

/// What an OpenCode chat may not read that a lane may: OpenCode's own settings folders, `~/.opencode` (which it searches
/// for `opencode.json(c)` and plugins whatever `XDG_CONFIG_HOME` says) and `~/.config/opencode`, each also where a
/// symlink points; only its program file (`program`, canonical) is read there. Its login and data stay readable
/// (`~/.local/share/opencode`). `file-read-data` is named: the lane profile's own allow names it, and a rule naming an
/// operation beats one naming its wildcard.
pub fn acp_reads(home: &str, program: &str) -> String {
    let mut closed: Vec<Option<String>> = [".opencode", ".config/opencode"].iter().flat_map(|r| with_target(under(home, r))).map(|p| sub(&p)).collect();
    closed.retain(|c| c.is_some());
    let mut s = String::from(";; An OpenCode chat: none of OpenCode's settings, plugins or packages in the home folder; its program only.\n(deny file-read-data\n");
    s.push_str(&join(closed));
    s.push_str(")\n");
    if let Some(p) = lit(program) {
        s.push_str(&format!("(allow file-read-data {p})\n"));
    }
    s
}

/// The ACP form is off where OpenCode chats are ([`coool_core::model::Provider::enabled`]: on unless
/// `COOOL_ACP_CHATS=0`), even for a direct caller.
pub fn acp_gate(enabled: bool) -> Result<(), String> {
    if enabled { Ok(()) } else { Err("coool lane wall: OpenCode chats are switched off (COOOL_ACP_CHATS=0)".into()) }
}

/// The Antigravity chat form is off where Antigravity chats are ([`coool_core::model::Provider::enabled`]: on unless
/// `COOOL_AGY_CHATS=0`), even for a direct caller.
pub fn agy_gate(enabled: bool) -> Result<(), String> {
    if enabled { Ok(()) } else { Err("coool lane wall: Antigravity chats are switched off (COOOL_AGY_CHATS=0)".into()) }
}

/// The installed agy, asked in its status wall: an older one's chat engine answers every program on this Mac, other
/// chats' commands among them (APP_SPEC "Ladder 3.18"), so no chat runs on it.
/// `program`: the one the chat is about to run; the status wall runs the first installed one, which must be the same.
fn agy_new_enough(program: &OsStr) -> Result<(), String> {
    let first = real_home().and_then(|h| resolve("agy", &h).ok()).map(|(_, p)| p);
    if first.as_deref() != Some(Path::new(program)) {
        return Err("coool lane wall: refusing a Gemini chat: this isn't the agy coool checked".into());
    }
    let said = status_command("agy", &["--version"]).and_then(|mut c| c.cmd.output().ok()).filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    agy_version_ok(&said)
}

fn agy_version_ok(said: &str) -> Result<(), String> {
    if coool_core::model::agy_chats_ok(said) {
        return Ok(());
    }
    let (a, b, c) = coool_core::model::AGY_CHATS_FROM;
    let have = said.lines().next().map(|l| l.chars().take(40).collect::<String>()).filter(|l| !l.is_empty()).map_or("its version couldn't be read".into(), |l| format!("this Mac has {l}"));
    Err(format!("coool lane wall: Gemini chats need Antigravity {a}.{b}.{c} or newer ({have}). Update it in a terminal: agy update"))
}

/// Whether file descriptor `fd` is a pipe or a socket (an OpenCode chat's stdin: the protocol's requests, never a
/// file or a terminal).
pub fn is_pipe(fd: i32) -> bool {
    // SAFETY: fstat only fills `st`.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return false;
    }
    matches!(st.st_mode & libc::S_IFMT, libc::S_IFIFO | libc::S_IFSOCK)
}

/// The environment variable that carries an OpenCode chat's server password (by name, never on a command line).
pub const ACP_PASSWORD: &str = "OPENCODE_SERVER_PASSWORD";

/// An OpenCode chat's environment: the lane's ([`lane_env`]), the caller's server password (32 to 128 letters and
/// digits: refused otherwise, so the server is never left open) and the chat's permission config, which the wall sets
/// itself from its own mode ([`coool_core::chat::opencode_chat_config`]: `workspace-write` asks before edits,
/// `read-only` denies them; whatever the caller put there is dropped).
pub fn acp_env(parent: impl Iterator<Item = (OsString, OsString)>, s: &Spec) -> Result<Vec<(OsString, OsString)>, String> {
    let parent: Vec<(OsString, OsString)> = parent.collect();
    let pw = parent.iter().find(|(k, _)| k == ACP_PASSWORD).map(|(_, v)| v.to_string_lossy().into_owned()).unwrap_or_default();
    if !(32..=128).contains(&pw.len()) || !pw.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("coool lane wall: an OpenCode chat needs its server password in {ACP_PASSWORD} (32 to 128 letters and digits)"));
    }
    let mut env = lane_env(parent.into_iter(), s);
    env.push((ACP_PASSWORD.into(), pw.into()));
    env.push(("OPENCODE_CONFIG_CONTENT".into(), coool_core::chat::opencode_chat_config(s.write).into()));
    // Neither the person's global OpenCode settings nor the project's: no MCP servers, plugins, agents or commands of
    // theirs start in a chat (a project's `opencode.json` could name a command to run as an MCP server; a remote one
    // waiting on a sign-in held a new session for a minute). Its login and models are in its data folder, still read.
    env.push(("XDG_CONFIG_HOME".into(), format!("{}/{ACP_CONFIG_DIR}", s.tmp).into()));
    env.push(("OPENCODE_DISABLE_PROJECT_CONFIG".into(), "1".into()));
    Ok(env)
}

/// An OpenCode chat's settings folder (`XDG_CONFIG_HOME`), empty, in the lane's temp folder.
pub const ACP_CONFIG_DIR: &str = "config";

/// What every Antigravity lane runs with (for this run only, never saved): no shell command at all (a brief is for
/// its file tools, which stay inside the wall). Its deny rules win over any allow rule (checked with the real CLI,
/// `real_agy_inside_the_wall`).
pub const AGY_SETTINGS: &str = r#"{"permissions":{"deny":["command(*)"]}}"#;

fn word_ok(w: &str, extra: &str) -> bool {
    w.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && w.len() <= 120 && w.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// A brief: not empty and not something a parser could take for a flag.
fn brief_ok(b: &str) -> bool {
    !b.trim().is_empty() && !b.starts_with('-')
}

/// `120s`, `4m`, `1m30s`, `0`.
fn duration_ok(d: &str) -> bool {
    let mut digits = false;
    let mut rest = d;
    if d.chars().all(|c| c.is_ascii_digit()) {
        return !d.is_empty() && d.len() <= 6;
    }
    while !rest.is_empty() {
        let n = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 || n > 6 {
            return false;
        }
        digits = true;
        rest = &rest[n..];
        let u = ["ms", "s", "m", "h"].into_iter().find(|u| rest.starts_with(u));
        let Some(u) = u else { return false };
        rest = &rest[u.len()..];
    }
    digits
}

/// Antigravity's arguments, as coool's lanes give them, or refused: `-p <brief> --model <id> [--mode
/// accept-edits|plan] [--output-format text] [--print-timeout <duration>]` (each once, in any order), or `models`,
/// `usage [--json]`, `--version`. Nothing else: no other flag, no `=` forms, no `--`, no brief that starts with `-`
/// (its parser would read it as a flag).
pub fn agy_args(args: &[String]) -> Result<Vec<String>, String> {
    let v: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(v.as_slice(), ["--version"] | ["models"] | ["usage"] | ["usage", "--json"]) {
        return Ok(args.to_vec());
    }
    let bad = |why: String| Err(format!("coool lane wall: an Antigravity lane runs `agy -p \"<brief>\" --model <model> [--mode accept-edits] --output-format text [--print-timeout <duration>]`, `agy models`, `agy usage [--json]` or `agy --version`: {why}"));
    let mut seen: Vec<&str> = Vec::new();
    let (mut brief, mut model) = (false, false);
    let mut i = 0;
    while i < v.len() {
        let f = v[i];
        let val = v.get(i + 1).copied();
        if seen.contains(&f) {
            return bad(format!("{f} twice"));
        }
        let ok = match (f, val) {
            ("-p", Some(b)) => {
                brief = true;
                brief_ok(b)
            }
            ("--model", Some(m)) => {
                model = true;
                word_ok(m, "._-")
            }
            ("--mode", Some(m)) => matches!(m, "accept-edits" | "plan"),
            ("--output-format", Some(o)) => o == "text",
            ("--print-timeout", Some(d)) => duration_ok(d),
            // Its state folder is the wall's choice (a fresh one in the run's temp folder), never the caller's.
            _ if f.trim_start_matches('-').replace('_', "-").starts_with("gemini-dir") || f.trim_start_matches('-').replace('_', "-").starts_with("app-data-dir") || f.trim_start_matches('-').replace('_', "-").starts_with("cli-dir-name") => {
                return bad(format!("{f} is not one of its arguments (coool gives every Antigravity run a state folder of its own)"));
            }
            _ => return bad(format!("{f} is not one of its arguments")),
        };
        if !ok {
            return bad(format!("{f} {} is not allowed", val.unwrap_or("")));
        }
        seen.push(f);
        i += 2;
    }
    if !brief || !model {
        return bad("it needs -p \"<brief>\" and --model <model>".into());
    }
    Ok(args.to_vec())
}

/// OpenCode's arguments, as coool's lanes give them, or refused: `run -m <provider/model> --dir <the folder>
/// --agent <plan|build> [--format default|json] [--variant <effort>] "<brief>"` (each once, in any order), or
/// `models [<provider>]`, `--version`. Nothing else: no `--auto`, `--attach`, `--command`, `--session`, `=` forms, `--`.
pub fn opencode_args(args: &[String], dir: &str) -> Result<Vec<String>, String> {
    let v: Vec<&str> = args.iter().map(String::as_str).collect();
    match v.as_slice() {
        ["--version"] | ["models"] => return Ok(args.to_vec()),
        ["models", p] if word_ok(p, "._-") => return Ok(args.to_vec()),
        _ => {}
    }
    let bad = |why: String| Err(format!("coool lane wall: an OpenCode lane runs `opencode run -m <model> --dir \"<dir>\" --agent <plan|build> --format default \"<brief>\"`, `opencode models [<provider>]` or `opencode --version`: {why}"));
    // Exactly: run -m <model> --dir <dir> --agent <a> [--format <f>] [--variant <v>] <brief>, in that order.
    let model_ok = |m: &str| m.split_once('/').is_some_and(|(p, id)| word_ok(p, "._-") && word_ok(id, "._:/-"));
    let dir_ok = |d: &str| Path::new(d).is_absolute() && canonical(Path::new(d)).to_string_lossy().trim_end_matches('/') == dir;
    let [run, m, model, d, given, ag, agent, rest @ ..] = v.as_slice() else {
        return bad("it needs run -m <model> --dir <dir> --agent <plan|build> and a brief, in that order".into());
    };
    if *run != "run" || *m != "-m" || *d != "--dir" || *ag != "--agent" {
        return bad("it needs run -m <model> --dir <dir> --agent <plan|build>, in that order".into());
    }
    if !model_ok(model) || !dir_ok(given) || !matches!(*agent, "plan" | "build") {
        return bad(format!("-m {model} --dir {given} --agent {agent} is not allowed"));
    }
    let Some((brief, mut opts)) = rest.split_last() else { return bad("no brief".into()) };
    if !brief_ok(brief) {
        return bad("the brief is empty or starts with -".into());
    }
    for (flag, check) in [("--format", (|x: &str| matches!(x, "default" | "json")) as fn(&str) -> bool), ("--variant", |x: &str| word_ok(x, "-"))] {
        if let [f, val, more @ ..] = opts
            && *f == flag
        {
            if !check(val) {
                return bad(format!("{f} {val} is not allowed"));
            }
            opts = more;
        }
    }
    if let Some(f) = opts.first() {
        return bad(format!("{f} is not one of its arguments here"));
    }
    Ok(args.to_vec())
}

/// `coool --coool-lane-wall …`: replaces this process with `sandbox-exec -p <profile> <command…>` in the folder, with
/// the lane's own environment and stdin from `/dev/null` (an OpenCode chat: [`acp_env`] and the caller's stdin).
/// Returns only on failure.
pub fn run(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    let Some(home) = real_home() else {
        eprintln!("coool lane wall: no home folder for this account");
        return 2;
    };
    coool_core::chat::walls::set_walk_cache(Some(home.join(WALK_CACHE)));
    if !Path::new(SANDBOX_EXEC).exists() {
        eprintln!("coool lane wall: {SANDBOX_EXEC} is missing; not running the lane unsandboxed");
        return 2;
    }
    let tmp = match lane_temp() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    pass_lease_on(&tmp);
    let p = match plan(args, &home, &tmp) {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir(&tmp);
            eprintln!("{e}");
            return 2;
        }
    };
    if let Err(e) = crate::wallshare::write_git_config(&tmp.join(GIT_SETTINGS), &p.spec.home) {
        eprintln!("coool lane wall: {e}");
        return 2;
    }
    let mut cmd = std::process::Command::new(SANDBOX_EXEC);
    cmd.args(&p.args).current_dir(&p.cwd).env_clear();
    if p.agy_acp {
        // An Antigravity chat: only where its chats are on, and the protocol's requests come on the caller's pipe.
        let checked = agy_gate(coool_core::model::Provider::Antigravity.enabled()).and_then(|_| agy_new_enough(&p.args[2])).and_then(|_| if is_pipe(0) { Ok(()) } else { Err("coool lane wall: an Antigravity chat's stdin must be a pipe (the protocol's requests)".to_string()) });
        if let Err(e) = checked {
            let _ = std::fs::remove_dir_all(&tmp);
            eprintln!("{e}");
            return 2;
        }
        cmd.envs(lane_env(std::env::vars_os(), &p.spec)).stdin(std::process::Stdio::inherit());
    } else if p.acp.is_some() {
        // An OpenCode chat: only where its chats are on, and the protocol's requests come on the caller's pipe.
        let checked = acp_gate(coool_core::model::Provider::OpenCode.enabled()).and_then(|_| if is_pipe(0) { Ok(()) } else { Err("coool lane wall: an OpenCode chat's stdin must be a pipe (the protocol's requests)".to_string()) });
        if let Err(e) = checked {
            let _ = std::fs::remove_dir_all(&tmp);
            eprintln!("{e}");
            return 2;
        }
        let _ = std::fs::create_dir(tmp.join(ACP_CONFIG_DIR));
        match acp_env(std::env::vars_os(), &p.spec) {
            Ok(env) => cmd.envs(env).stdin(std::process::Stdio::inherit()),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                eprintln!("{e}");
                return 2;
            }
        };
    } else {
        cmd.envs(lane_env(std::env::vars_os(), &p.spec)).stdin(std::process::Stdio::null());
    }
    if p.spec.tool == Tool::Antigravity {
        return run_agy(cmd, &p, &tmp);
    }
    let e = cmd.exec();
    eprintln!("coool lane wall: {e}");
    2
}

/// The child an Antigravity run's wall waits for (its pid), and whether the wall was asked to stop it.
static AGY_CHILD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static AGY_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn agy_forward(sig: libc::c_int) {
    AGY_STOPPED.store(true, std::sync::atomic::Ordering::SeqCst);
    let c = AGY_CHILD.load(std::sync::atomic::Ordering::SeqCst);
    if c > 0 {
        // SAFETY: kill is async-signal-safe; the pid is this process's own unreaped child.
        unsafe { libc::kill(c, sig) };
    }
}

/// An Antigravity run (APP_SPEC "Ladder 3.15"): its state folder seeded with a fresh copy of coool's own login
/// (refused without it, but for `agy --version`; never the person's login), the run waited for (a stop asked of the
/// wall goes to agy). Nothing goes back to coool's login. Its output passes through unchanged (a chat's stdout, the
/// protocol, isn't even read); when agy says there it isn't signed in although coool gave it its sign-in, the wall
/// says plainly that coool's sign-in has expired. Returns its status (128 + a signal's number).
fn run_agy(mut cmd: std::process::Command, p: &Plan, tmp: &Path) -> i32 {
    use coool_core::agyhome::{self, SeedError};
    use std::os::unix::process::ExitStatusExt;
    let home = PathBuf::from(&p.spec.home);
    let root = PathBuf::from(p.spec.agy_root.as_deref().unwrap_or_default());
    // A chat's state folder keeps its conversation, never the copy of coool's token: gone on every end, started or not.
    let done = |code: i32| {
        if p.agy_acp {
            agyhome::end_chat_run(&root);
        }
        let _ = std::fs::remove_dir_all(tmp);
        code
    };
    // A chat's lease, held for its run's whole life (passed on to it): one run per chat, and never swept meanwhile.
    let _lease = if p.agy_acp {
        let id = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lease = agyhome::own_tree(&home, &[agyhome::CHATS]).and_then(|_| agyhome::take_lease(&agyhome::chat_lease_path(&home, &id), false));
        match lease {
            Ok(l) => {
                use std::os::fd::AsRawFd;
                let fd = l.0.as_raw_fd();
                // SAFETY: clears close-on-exec on a descriptor this process owns.
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::fcntl(fd, libc::F_GETFD) & !libc::FD_CLOEXEC) };
                Some(l)
            }
            Err(e) => {
                eprintln!("coool lane wall: Antigravity's state folder: {e}");
                let _ = std::fs::remove_dir_all(tmp);
                return 2;
            }
        }
    } else {
        None
    };
    let seeded = match agyhome::seed(&home, &root) {
        Ok(()) => true,
        Err(SeedError::NotSignedIn) if !p.agy_login => false,
        Err(SeedError::NotSignedIn) => {
            eprintln!("coool lane wall: {}", agyhome::SIGN_IN_NEEDED);
            return done(2);
        }
        Err(SeedError::Failed(e)) => {
            eprintln!("coool lane wall: Antigravity's state folder: {e}");
            return done(2);
        }
    };
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: installs a handler that only stores and forwards the signal.
        unsafe { libc::signal(sig, agy_forward as *const () as libc::sighandler_t) };
    }
    // Its output passes through as it comes; a lane's both streams are read on the way, a chat's stderr only.
    cmd.stderr(std::process::Stdio::piped());
    if !p.agy_acp {
        cmd.stdout(std::process::Stdio::piped());
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("coool lane wall: {e}");
            return done(2);
        }
    };
    AGY_CHILD.store(child.id() as i32, std::sync::atomic::Ordering::SeqCst);
    if AGY_STOPPED.load(std::sync::atomic::Ordering::SeqCst) {
        // SAFETY: our own unreaped child.
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    }
    let mut pipes: Vec<std::thread::JoinHandle<bool>> = Vec::new();
    if let Some(o) = child.stdout.take() {
        pipes.push(std::thread::spawn(move || pass_through(o, std::io::stdout())));
    }
    if let Some(e) = child.stderr.take() {
        pipes.push(std::thread::spawn(move || pass_through(e, std::io::stderr())));
    }
    let st = child.wait();
    AGY_CHILD.store(0, std::sync::atomic::Ordering::SeqCst);
    let said_out = pipes.into_iter().fold(false, |a, t| t.join().unwrap_or(false) || a);
    if seeded && said_out {
        eprintln!("coool lane wall: {}", agyhome::SIGN_IN_EXPIRED);
    }
    let code = match st {
        Ok(st) => st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0)),
        Err(e) => {
            eprintln!("coool lane wall: {e}");
            2
        }
    };
    done(code)
}

/// Copies `from` to `to` as it comes (each read written and flushed at once) and tells whether it said agy isn't
/// signed in ([`coool_core::agyhome::says_signed_out`], read over the last few KB so a phrase split between reads
/// still counts).
fn pass_through(mut from: impl std::io::Read, mut to: impl std::io::Write) -> bool {
    let mut buf = [0u8; 8192];
    let mut tail = String::new();
    let mut said = false;
    loop {
        match from.read(&mut buf) {
            Ok(0) => return said,
            Ok(n) => {
                let _ = to.write_all(&buf[..n]);
                let _ = to.flush();
                if !said {
                    tail.push_str(&String::from_utf8_lossy(&buf[..n]));
                    said = coool_core::agyhome::says_signed_out(&tail);
                    if tail.len() > 4096 {
                        let mut cut = tail.len() - 1024;
                        while !tail.is_char_boundary(cut) {
                            cut += 1;
                        }
                        tail = tail[cut..].to_string();
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return said,
        }
    }
}

pub const COMMAND_FLAG: &str = coool_core::lanes::COMMAND_WALL_FLAG;

/// What the command wall runs: `sandbox-exec`'s arguments and the spec.
#[derive(Debug, PartialEq, Eq)]
pub struct CommandPlan {
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
    pub spec: Spec,
    /// The command's temp folder, in the project: `<dir>/.coool-tmp/<random>` ([`prepare_work`] makes it).
    pub work: PathBuf,
    /// The folder of coool's records of the temp folders it made ([`WORK_RECORDS`] in the home folder given).
    pub records: PathBuf,
}

/// The folder in a project holding each command's temp folder ([`CommandPlan::work`]). Inside the project, every name
/// made there passes the project's protected and secret-name rules, so its folders may be removed and renamed (a
/// package manager's temp folders) without a tree from outside being moved in. coool makes it (never a symlink: the
/// command can't replace it), marks it with its own `.gitignore` (git ignores it by itself), and removes each command's folder after,
/// inside the wall.
pub const WORK_TMP: &str = coool_core::chat::walls::WORK_TMP;

/// What the command wall adds to the lane profile: no TCP connection to any of coool's chat ports
/// ([`coool_core::chat::walls::chat_ports`], where every chat's servers listen: each `run` server and OpenCode server,
/// in the app or the chat host, open now or later) at any address (`*`: 127.0.0.1, `localhost`, 0.0.0.0, `::1`, this
/// Mac's other addresses; another host's same port too, which costs nothing), and no listening on them at any address
/// (a command holding them all would keep every chat from starting). The rest of the network stays open.
pub fn command_rules() -> String {
    let mut s = String::from("\n;; A command of an OpenCode chat: never any chat's servers (coool's run servers, OpenCode's servers), all on coool's chat ports, nor\n;; those ports taken.\n");
    for p in coool_core::chat::walls::chat_ports() {
        s.push_str(&format!("(deny network-outbound (remote ip \"*:{p}\"))\n(deny network-bind (local ip \"*:{p}\"))\n"));
    }
    s
}

/// Before each command: coool's own program (`exe`) and every OpenCode and Antigravity CLI coool knows in `home` (as
/// installed, canonical) have one name each ([`coool_core::chat::walls::single_link`]): a hard link elsewhere could be
/// in the project, where a command could change the program the next chat (or the person) runs.
pub fn single_links(home: &Path, exe: Option<&Path>) -> Result<(), String> {
    let exe = exe.ok_or("coool command wall: coool's own program can't be found")?;
    coool_core::chat::walls::single_link(&canonical(exe), "coool's own program").map_err(|e| format!("coool command wall: {e}"))?;
    for t in [Tool::Opencode, Tool::Antigravity] {
        for p in t.installs(home).into_iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file())) {
            coool_core::chat::walls::single_link(&canonical(&p), &format!("{}'s program", t.name())).map_err(|e| format!("coool command wall: {e}"))?;
        }
    }
    Ok(())
}

/// Reads the command wall's arguments (after its flag): exactly `<dir> -- /bin/sh -c <command>`, `<dir>` a project as
/// the lane wall's (`project_dir`), the command not empty, not starting with `-`, at most 16 KiB. The profile: a
/// lane's with no tool folders ([`Tool::Command`]: every CLI's folders and the person's secrets closed), the project
/// writable but its protected names, then [`command_rules`].
pub fn command_plan(args: &[String], home: &Path, tmp: &Path) -> Result<CommandPlan, String> {
    let usage = || format!("coool command wall: usage: coool {COMMAND_FLAG} <dir> -- /bin/sh -c <command>");
    let raw = args.first().ok_or_else(usage)?;
    let v: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    let ["--", "/bin/sh", "-c", command] = v.as_slice() else { return Err(usage()) };
    if let Some(why) = coool_core::chat::run_refusal(command) {
        return Err(format!("coool command wall: {why}"));
    }
    let (dir, home_s, tmp_s) = project_dir(raw, home, tmp)?;
    let git = git_dirs(&dir);
    let mut repo_git = git.clone();
    repo_git.push(format!("{dir}/.git"));
    if let Some(gd) = worktree_gitdir(&dir) {
        repo_git.push(gd);
    }
    let path_tools: Vec<String> = crate::setupwall::path_tools(&std::env::var_os("PATH").unwrap_or_default(), &home_s).into_iter().filter(|t| t.get(home_s.len() + 1..).is_some_and(|r| r.starts_with('.'))).collect();
    let mut spec = Spec { tool: Tool::Command, write: true, dir: dir.clone(), home: home_s, tmp: tmp_s, private: private_root(), git, path_tools, hidden: Vec::new(), state: false, protect: Vec::new(), guarded: Some(Vec::new()), secret_files: true, acp_locks: false, agy_root: None };
    // The folder itself checked first (as a lane's): the screened settings files and sealed folders below are inside
    // the project by nature, and stay unreadable.
    if spec.secrets().iter().any(|s| inside(&dir, s) || inside(s, &dir)) {
        return Err(format!("coool command wall: refusing {dir}: it is, holds or sits in a folder a command may never touch"));
    }
    let g = project_guards(&dir)?;
    if let Some(why) = &g.unknown {
        return Err(format!("coool command wall: {}", unknown_repos(&dir, why)));
    }
    repo_git.extend(g.git_dirs.iter().cloned());
    let mut hidden = crate::wallshare::repo_configs_with_secrets(&repo_git);
    hidden.extend(g.sealed);
    hidden.sort();
    hidden.dedup();
    (spec.hidden, spec.protect, spec.guarded) = (hidden, g.protect, g.guarded);
    let mut prof = profile(&spec);
    prof.push_str(&command_rules());
    let top = format!("{dir}/{WORK_TMP}");
    let (Some(top_lit), Some(top_sub)) = (lit(&top), sub(&top)) else { return Err(format!("coool command wall: {dir} can't be written into the sandbox profile")) };
    let Some(ignore_lit) = lit(&format!("{top}/.gitignore")) else { return Err(format!("coool command wall: {dir} can't be written into the sandbox profile")) };
    prof.push_str(&format!("\n;; The commands' temp folders: the folder holding them, and coool's mark in it, never replaced, removed, renamed or\n;; changed; sockets there allowed.\n(deny file-write* {top_lit} {ignore_lit})\n(allow network-outbound (remote unix-socket {top_sub}))\n"));
    // This command's own temp folder, chosen first: the pip exception below names exactly it.
    let work = PathBuf::from(format!("{top}/{}", crate::setupwall::random_hex(8)?));
    let ws = work.to_string_lossy().into_owned();
    let Some(work_sub) = sub(&ws) else { return Err(format!("coool command wall: {dir} can't be written into the sandbox profile")) };
    // pip copies certifi's bundle to `$TMPDIR/tmp<8>cacert.pem` (Python's tempfile) and removes it again; its name is a
    // secret's (`*.pem`), so without this it stays behind in every command's temp folder (checked in the sandbox Mac).
    // Removing exactly that, directly in this command's own fresh temp folder, and nothing else; what the hooks
    // setting keeps and the sealed and hidden paths stay denied (named again after it: a rule naming the operation
    // beats one naming its wildcard, and of two naming it the later wins).
    let n = crate::view3d::wall::levels(depth(&ws));
    let py = "[a-z0-9_]".repeat(8);
    prof.push_str(&format!(";; pip's temporary copy of certifi's bundle, removed again (this command's temp folder only).\n(allow file-write-unlink (require-all {work_sub} (vnode-type REGULAR-FILE) (regex #\"^{n}/tmp{py}cacert[.]pem$\")))\n"));
    let again: Vec<Option<String>> = spec.protect.iter().chain(&spec.hidden).map(|x| sub(x)).collect();
    if !again.is_empty() {
        prof.push_str(";; ...but never what the hooks setting keeps, nor a sealed or hidden path.\n(deny file-write-unlink\n");
        prof.push_str(&join(again));
        prof.push_str(")\n");
    }
    let a: Vec<OsString> = vec!["-p".into(), prof.into(), "/bin/sh".into(), "-c".into(), OsString::from(*command)];
    let records = Path::new(&spec.home).join(WORK_RECORDS);
    Ok(CommandPlan { cwd: PathBuf::from(&dir), args: a, spec, work, records })
}

/// Where coool records each command temp folder it makes ([`prepare_work`]), in coool's data folder (which neither
/// wall can read or write), relative to the home folder: one file per folder, named as it, holding when it was made
/// and the project's canonical path.
pub const WORK_RECORDS: &str = "Library/Application Support/coool/command-work";

/// Where the discovery walk keeps its listings between walls (`coool_core::chat::walls::set_walk_cache`), relative to
/// the home folder: coool's data folder, which neither wall can read or write.
pub const WALK_CACHE: &str = "Library/Application Support/coool/walk-cache";

/// The most folders a profile guards one by one ([`project_guards`]); more, and every folder in the project is.
pub const MAX_GUARDED: usize = 4000;

/// What an OpenCode chat's walls keep in a project ([`project_guards`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Guards {
    /// Written nowhere: what each repository's hooks setting depends on in the project (its hooks folder, the
    /// symlinks on the way, the first missing folder; [`coool_core::chat::walls::repo`]).
    pub protect: Vec<String>,
    /// The folders above the protected and secret-named paths: never renamed, removed or cloned. None: every folder.
    pub guarded: Option<Vec<String>>,
    /// Nested `.git` entries git couldn't answer for: neither read nor written.
    pub sealed: Vec<String>,
    /// Every repository's git folders found (their settings files are screened for credentials).
    pub git_dirs: Vec<String>,
    /// Why where every repository in the project takes its hooks from isn't known
    /// ([`coool_core::chat::walls::RepoKeeps::unknown`]): no wall that writes the project starts. None: known.
    pub unknown: Option<String>,
}

/// The plain refusal of a wall that would write `dir` while its repositories' hooks aren't all known ([`Guards::unknown`]).
fn unknown_repos(dir: &str, why: &str) -> String {
    format!("coool can't tell where every git repository in {dir} takes its hooks from ({why}), so nothing may change files there: no build chat or command runs in this folder")
}

/// What a wall that writes a project (a build chat's, a command's) keeps besides the protected names, from a bounded
/// walk ([`coool_core::chat::walls::protected_paths`]): for the project's repository and each nested one the walk
/// finds, what its `core.hooksPath` depends on (a nested `.git` git doesn't answer for is sealed); and the folders
/// above the protected and secret-named paths already there, or None when the walk hit its limits, couldn't read an
/// entry, or found more than [`MAX_GUARDED`]: then no folder in the project may be renamed or removed. A protected
/// file added after the wall starts, in a new folder, has no guarded folders until the next start.
pub fn project_guards(dir: &str) -> Result<Guards, String> {
    use coool_core::chat::walls;
    let d = Path::new(dir);
    let s = |p: &PathBuf| p.to_string_lossy().into_owned();
    // The one enumeration of the project's repositories (an ACP chat's rewind holds the same paths).
    let k = walls::repo_keeps(d);
    let (found, complete) = (k.found, k.complete);
    let mut g = Guards { git_dirs: k.git_dirs.iter().map(s).collect(), sealed: k.sealed.iter().map(s).collect(), protect: k.keep.iter().map(s).collect(), unknown: k.unknown, ..Guards::default() };
    if g.protect.iter().chain(&g.sealed).any(|h| sub(h).is_none()) {
        return Err(format!("coool wall: a git hooks path or repository in {dir} can't be written into the sandbox profile"));
    }
    let guarded: Vec<String> = walls::guarded_folders(d, &found).iter().map(s).collect();
    if complete && guarded.len() <= MAX_GUARDED && guarded.iter().all(|g| lit(g).is_some()) {
        g.guarded = Some(guarded);
    } else {
        eprintln!("coool wall: {dir} couldn't be mapped whole (too big, or a folder it can't read), so no folder in it can be renamed or removed in this run");
    }
    Ok(g)
}

/// A command's environment: the lane's allowlist ([`lane_env`]), no pager or prompt, and `TMPDIR` and the package
/// managers' caches in its temp folder in the project ([`CommandPlan::work`]; their folders in the home folder are
/// read-only to it).
pub fn command_env(parent: impl Iterator<Item = (OsString, OsString)>, p: &CommandPlan) -> Vec<(OsString, OsString)> {
    let parent: Vec<(OsString, OsString)> = parent.collect();
    // The command's marker (coool's `run` tool, crates/core/src/chat/acp/run.rs `MARK_VAR`): passed through when it has
    // its shape (two runs of 16 hex digits), so coool can find what the command leaves running outside its group.
    let mark = parent.iter().find(|(k, v)| k == coool_core::lanes::RUN_MARK_VAR && run_mark(&v.to_string_lossy())).cloned();
    let mut env: Vec<(OsString, OsString)> = lane_env(parent.into_iter(), &p.spec).into_iter().filter(|(k, _)| k != "TMPDIR").collect();
    env.extend(mark);
    let work = p.work.to_string_lossy();
    env.push(("TMPDIR".into(), format!("{work}/").into()));
    for (k, v) in [("GIT_TERMINAL_PROMPT", "0"), ("PAGER", "cat"), ("GIT_PAGER", "cat"), ("CI", "1")] {
        env.push((k.into(), v.into()));
    }
    for (k, sub) in [("npm_config_cache", "npm"), ("YARN_CACHE_FOLDER", "yarn"), ("PIP_CACHE_DIR", "pip"), ("UV_CACHE_DIR", "uv"), ("GOCACHE", "go-build")] {
        env.push((k.into(), format!("{work}/cache/{sub}").into()));
    }
    env
}

/// A `run` command's marker: `<16 hex>-<16 hex>`.
fn run_mark(v: &str) -> bool {
    let hex = |s: &str| s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    v.split_once('-').is_some_and(|(a, b)| hex(a) && hex(b))
}

/// How long a command's temp folder may be left behind (a command killed with its wrapper) before the next command
/// removes it: past the longest a command may run (600 s).
const WORK_STALE: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// Whether `name` is one of coool's own command temp folder names ([`command_plan`]: 16 lowercase hex digits).
pub fn work_name(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Makes the command's temp folder ([`CommandPlan::work`]), from coool's side before the wall. Nothing runs when git
/// tracks anything under `<dir>/.coool-tmp` (the message names it). `<dir>/.coool-tmp` is made if missing (0700, then
/// its `.gitignore`: coool's mark and `*`, so git ignores the folder by itself; made new, never through a link); one
/// already there is used only if it is a real folder of this user holding exactly that mark, else nothing runs.
/// Left-behind command folders are removed inside the command's own wall ([`remove_in_wall`]) only when coool's own
/// record says it made them, for this project, more than [`WORK_STALE`] ago: nothing in the project chooses what is
/// removed. Then the command's own folder, recorded first, made new.
pub fn prepare_work(p: &CommandPlan) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    let top = p.cwd.join(WORK_TMP);
    if coool_core::chat::walls::git_tracks(&p.cwd, WORK_TMP) {
        return Err(format!("coool command wall: git tracks files in {}, the folder coool keeps its command temp folders in; not running the command. Move those files out of it (or rename the folder) and run the command again.", top.display()));
    }
    let mark = top.join(".gitignore");
    let me = unsafe { libc::getuid() };
    let real = |m: &std::fs::Metadata| m.file_type().is_dir() && m.uid() == me;
    let theirs = || format!("coool command wall: {} isn't coool's (a folder of yours with coool's mark in it); not running the command. Move it away and run the command again.", top.display());
    match std::fs::symlink_metadata(&top) {
        Ok(m) if real(&m) => {
            let ok = std::fs::symlink_metadata(&mark).is_ok_and(|m| m.file_type().is_file() && m.uid() == me)
                && std::fs::read_to_string(&mark).is_ok_and(|t| t == coool_core::chat::walls::work_tmp_gitignore());
            if !ok {
                return Err(theirs());
            }
        }
        Ok(_) => return Err(theirs()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new().mode(0o700).create(&top).map_err(|e| format!("coool command wall: {}: {e}", top.display()))?;
            if !std::fs::symlink_metadata(&top).is_ok_and(|m| real(&m)) {
                return Err(format!("coool command wall: {} changed while it was made; not running the command", top.display()));
            }
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&mark).map_err(|e| format!("coool command wall: {}: {e}", mark.display()))?;
            f.write_all(coool_core::chat::walls::work_tmp_gitignore().as_bytes()).map_err(|e| format!("coool command wall: {}: {e}", mark.display()))?;
        }
        Err(e) => return Err(format!("coool command wall: {}: {e}", top.display())),
    }
    let project = p.cwd.to_string_lossy();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    for (name, made) in work_records(&p.records, &project) {
        if now.saturating_sub(made) > WORK_STALE.as_secs() {
            remove_in_wall(p, &top.join(&name));
            let _ = std::fs::remove_file(p.records.join(&name));
        }
    }
    let name = p.work.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !work_name(&name) {
        return Err(format!("coool command wall: {} isn't one of coool's temp folder names; not running the command", p.work.display()));
    }
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&p.records).map_err(|e| format!("coool command wall: {}: {e}", p.records.display()))?;
    let rec = p.records.join(&name);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&rec).map_err(|e| format!("coool command wall: {}: {e}", rec.display()))?;
    if let Err(e) = f.write_all(format!("{now}\n{project}").as_bytes()) {
        let _ = std::fs::remove_file(&rec);
        return Err(format!("coool command wall: {}: {e}", rec.display()));
    }
    // Not made by coool now (already there, or not where it should be): no record of it.
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&p.work) {
        let _ = std::fs::remove_file(&rec);
        return Err(format!("coool command wall: {}: {e}", p.work.display()));
    }
    if canonical(&p.work) != canonical(&p.cwd).join(WORK_TMP).join(p.work.file_name().unwrap_or_default()) {
        let _ = std::fs::remove_dir(&p.work);
        let _ = std::fs::remove_file(&rec);
        return Err(format!("coool command wall: {} isn't where it should be; not running the command", p.work.display()));
    }
    Ok(())
}

/// coool's records ([`WORK_RECORDS`]) of the temp folders it made in the project `project` (canonical): each one's
/// name (16 hex digits) and when it was made (seconds since 1970). A record that isn't plainly coool's is skipped.
pub fn work_records(records: &Path, project: &str) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(records).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !work_name(&name) || !e.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let Some((made, dir)) = text.split_once('\n') else { continue };
        if let Ok(made) = made.parse::<u64>()
            && dir == project
        {
            v.push((name, made));
        }
    }
    v.sort();
    v
}

/// Removes `path` (a command temp folder, by its exact path) inside the command's own wall: `/bin/rm -rf` under the
/// same profile, so nothing the command itself couldn't remove goes (a protected file moved in stays). Best effort:
/// what the wall refuses is left.
pub fn remove_in_wall(p: &CommandPlan, path: &Path) {
    if !Path::new(SANDBOX_EXEC).exists() || p.args.len() < 2 {
        return;
    }
    let _ = std::process::Command::new(SANDBOX_EXEC)
        .arg("-p")
        .arg(&p.args[1])
        .arg("/bin/rm")
        .arg("-rf")
        .arg("--")
        .arg(path)
        .current_dir(&p.cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Removes the command's temp folder, inside its wall ([`remove_in_wall`]), and coool's record of it; nothing when
/// there is no record (coool didn't make it: [`prepare_work`] refused).
pub fn remove_work(p: &CommandPlan) {
    let Some(rec) = p.work.file_name().map(|n| p.records.join(n)) else { return };
    if std::fs::symlink_metadata(&rec).is_err() {
        return;
    }
    remove_in_wall(p, &p.work);
    let _ = std::fs::remove_file(&rec);
}

/// The command wall runs where a chat that uses it is on: OpenCode's (unless `COOOL_ACP_CHATS=0`) or Antigravity's
/// (unless `COOOL_AGY_CHATS=0`).
pub fn command_gate() -> Result<(), String> {
    use coool_core::model::Provider;
    command_gate_when(Provider::OpenCode.enabled(), Provider::Antigravity.enabled())
}

fn command_gate_when(opencode: bool, agy: bool) -> Result<(), String> {
    if opencode || agy { Ok(()) } else { acp_gate(false) }
}

/// `coool --coool-command-wall …`: runs one command of an OpenCode build chat inside the command wall and waits for
/// it (the caller, coool's `run` server, enforces the time and output limits and kills the process group). Only where
/// OpenCode chats are on; never without `sandbox-exec`. Returns the command's status (128 + a signal's number).
pub fn run_command(args: &[String]) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    if let Err(e) = command_gate() {
        eprintln!("{e}");
        return 2;
    }
    let Some(home) = real_home() else {
        eprintln!("coool command wall: no home folder for this account");
        return 2;
    };
    coool_core::chat::walls::set_walk_cache(Some(home.join(WALK_CACHE)));
    if !Path::new(SANDBOX_EXEC).exists() {
        eprintln!("coool command wall: {SANDBOX_EXEC} is missing; not running the command unsandboxed");
        return 2;
    }
    let tmp = match lane_temp() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    pass_lease_on(&tmp);
    let exe = std::env::current_exe().ok();
    let p = match single_links(&home, exe.as_deref()).and_then(|_| command_plan(args, &home, &tmp)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            let _ = std::fs::remove_dir_all(&tmp);
            return 2;
        }
    };
    let done = |code: i32| {
        let _ = std::fs::remove_dir_all(&tmp);
        remove_work(&p);
        code
    };
    if let Err(e) = prepare_work(&p) {
        eprintln!("{e}");
        return done(2);
    }
    if let Err(e) = crate::wallshare::write_git_config(&tmp.join(GIT_SETTINGS), &p.spec.home) {
        eprintln!("coool command wall: {e}");
        return done(2);
    }
    let status = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).env_clear().envs(command_env(std::env::vars_os(), &p)).stdin(std::process::Stdio::null()).status();
    match status {
        Ok(st) => done(st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))),
        Err(e) => {
            eprintln!("coool command wall: {e}");
            done(2)
        }
    }
}

/// The status and usage calls coool makes by itself (`ladder.rs`): only these, each run as its tool's installed CLI
/// (by identity, never through `PATH`) inside a status wall: no project, the tool's own folders and toolchains
/// readable, its login reachable, the network open, nothing writable but a fresh temp folder and the tool's own state (its log and database: never its programs, packages, plugins or settings). So nothing a
/// lane planted in the tool's folders runs outside a wall. None when the tool isn't installed, the call isn't one of
/// these, or the wall can't be built (then coool makes no call).
pub fn status_command(program: &str, args: &[&str]) -> Option<StatusCall> {
    let ok = match program {
        "opencode" => matches!(args, ["--version"] | ["auth", "list"] | ["models", "opencode-go"] | ["stats", "--days", "30"]),
        "agy" => matches!(args, ["--version"] | ["usage", "--json"] | ["models"]),
        _ => false,
    };
    if !ok || !Path::new(SANDBOX_EXEC).exists() {
        return None;
    }
    let home = real_home()?;
    let (tool, bin) = resolve(program, &home).ok()?;
    let tmp = lane_temp().ok()?;
    let home_s = canonical(&home).to_string_lossy().into_owned();
    let mut spec = status_spec(tool, &home_s, &tmp.to_string_lossy());
    let mut argv: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    if tool == Tool::Antigravity {
        // Its own state folder, seeded with coool's login (APP_SPEC "Ladder 3.15"); none: only `--version` runs.
        use coool_core::agyhome::{SeedError, seed};
        let root = format!("{}/{AGY_RUN_DIR}", spec.tmp);
        match seed(Path::new(&home_s), Path::new(&root)) {
            Ok(()) => {}
            Err(SeedError::NotSignedIn) if args == ["--version"] => {}
            Err(_) => {
                let _ = std::fs::remove_dir_all(&tmp);
                return None;
            }
        }
        argv = agy_lane_argv(&argv, false);
        spec.agy_root = Some(root.clone());
    }
    let mut cmd = std::process::Command::new(SANDBOX_EXEC);
    cmd.arg("-p").arg(profile(&spec)).arg(bin).args(argv).current_dir(&tmp).env_clear().envs(lane_env(std::env::vars_os(), &spec)).stdin(std::process::Stdio::null());
    Some(StatusCall { cmd, tmp })
}

/// The status wall's spec: a lane's profile with no project and its own temp folder (OpenCode can't answer without writing its log and database).
pub fn status_spec(tool: Tool, home: &str, tmp: &str) -> Spec {
    let home = home.trim_end_matches('/').to_string();
    let path_tools = crate::setupwall::path_tools(&std::env::var_os("PATH").unwrap_or_default(), &home).into_iter().filter(|t| t.get(home.len() + 1..).is_some_and(|r| r.starts_with('.'))).collect();
    Spec { tool, write: false, dir: String::new(), home, tmp: tmp.trim_end_matches('/').to_string(), private: private_root(), git: Vec::new(), path_tools, hidden: Vec::new(), state: true, protect: Vec::new(), guarded: Some(Vec::new()), secret_files: false, acp_locks: false, agy_root: None }
}

/// One status call: its command, and its temp folder (removed on drop).
pub struct StatusCall {
    pub cmd: std::process::Command,
    tmp: PathBuf,
}

impl Drop for StatusCall {
    fn drop(&mut self) {
        release_lane_temp(&self.tmp);
    }
}

/// `coool --coool-agy-login`: the person's own "Sign in to Antigravity for coool" (APP_SPEC "Ladder 3.15"), run in a
/// terminal coool opens for them: agy's own `login`, with a fresh folder in its temp folder as its home (the token in
/// its file there: [`coool_core::agyhome::FORCE_FILE_ENV`]), inside a wall of its own: the Antigravity status wall with
/// that folder as its only state (so it can't reach the person's own agy folders, any keychain or `/usr/bin/security`,
/// whatever agy does), plus [`LOGIN_RULES`] (the terminal, and opening the browser for Google's sign-in page). When agy
/// is done, coool (outside the wall) takes the token as its login ([`coool_core::agyhome::adopt_sign_in`]): coool's
/// login folder is never in any wall.
pub const LOGIN_FLAG: &str = "--coool-agy-login";

/// What the sign-in's wall adds to the status wall: its terminal, and opening the browser (agy runs `open <url>`).
pub const LOGIN_RULES: &str = "\n;; coool's Antigravity sign-in (the person's own action, in a terminal): its one terminal, and the browser for the sign-in page\n;; (`lsopen` can't be narrowed to one address in a sandbox profile: it opens what agy asks, as the person's click would).\n(allow lsopen)\n(allow process-exec (literal \"/usr/bin/open\"))\n";

/// The sign-in's terminal: `/dev/tty` and the one terminal device it runs in (`/dev/ttys<n>`), nothing else.
pub fn login_tty_rules(tty: &str) -> Result<String, String> {
    let ok = tty.strip_prefix("/dev/ttys").is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return Err(format!("coool: the sign-in runs in a terminal window ({tty} isn't one)"));
    }
    Ok(format!("(allow file-read* file-write* file-ioctl (literal \"/dev/tty\") (literal \"{tty}\"))\n"))
}

/// The Antigravity program the sign-in may run: the installed agy (as `resolve` finds it), with one name only and in
/// no folder any wall can write (the checks an Antigravity chat's program passes), and coool's own program the same.
pub fn sign_in_program(home: &Path) -> Result<PathBuf, String> {
    let program = match resolve("agy", home) {
        Ok((Tool::Antigravity, p)) => p,
        _ => return Err("Antigravity (agy) isn't installed where coool looks for it (~/.local/bin/agy, Homebrew). Install it first: curl -fsSL https://antigravity.google/cli/install.sh | bash".into()),
    };
    coool_core::chat::walls::single_link(&program, "Antigravity's program").map_err(|e| format!("coool: not signing in: {e}"))?;
    let exe = std::env::current_exe().map_err(|e| format!("coool's own program can't be found: {e}"))?;
    coool_core::chat::walls::single_link(&canonical(&exe), "coool's own program").map_err(|e| format!("coool: not signing in: {e}"))?;
    let spec = status_spec(Tool::Antigravity, &home.to_string_lossy(), &user_temp().map(|t| t.join(format!("{LANE_TMP}x")).to_string_lossy().into_owned()).unwrap_or_default());
    if let Some(t) = program_writable(&spec, &program) {
        return Err(format!("coool: not signing in: Antigravity's program ({}) is in {t}, which a wall can write", program.display()));
    }
    Ok(program)
}

/// The sign-in's wall: `sandbox-exec`'s arguments (the profile, agy, `login`; its `HOME` the fresh folder) for the
/// account whose home is `home` (canonical), with `tmp` its temp folder, `program` agy (canonical) and `login` the
/// fresh state folder it signs in on, inside `tmp` (never coool's login folder); and its spec.
pub fn login_plan(home: &str, tmp: &str, program: &Path, login: &str, tty: &str) -> Result<(Vec<OsString>, Spec), String> {
    let login = login.to_string();
    if !login.starts_with(&format!("{}/", tmp.trim_end_matches('/'))) || login.contains("/../") {
        return Err("coool: the sign-in runs on a fresh folder in its own temp folder only".into());
    }
    if sub(&login).is_none() {
        return Err("coool: the sign-in folder's path can't be written into the sandbox profile".into());
    }
    let mut spec = status_spec(Tool::Antigravity, home, tmp);
    spec.agy_root = Some(login.clone());
    let mut prof = profile(&spec);
    prof.push_str(LOGIN_RULES);
    prof.push_str(&login_tty_rules(tty)?);
    let a: Vec<OsString> = vec!["-p".into(), prof.into(), program.into(), "login".into()];
    Ok((a, spec))
}

/// Runs [`LOGIN_FLAG`]: replaces this process with agy's sign-in in its wall. Returns only on failure.
pub fn run_login() -> i32 {
    let fail = |e: String| {
        eprintln!("coool: {e}");
        2
    };
    let Some(home) = real_home() else { return fail("no home folder for this account".into()) };
    if !Path::new(SANDBOX_EXEC).exists() {
        return fail(format!("{SANDBOX_EXEC} is missing; not signing in unsandboxed"));
    }
    let home = canonical(&home);
    let program = match sign_in_program(&home) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    // The terminal it runs in (stdin's).
    // SAFETY: ttyname returns a static string or null.
    let tty = unsafe {
        let t = libc::ttyname(0);
        if t.is_null() { String::new() } else { std::ffi::CStr::from_ptr(t).to_string_lossy().into_owned() }
    };
    let tmp = match lane_temp() {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    // agy signs in on a fresh folder of its own; coool's login folder is never in any wall. Once agy is done, its
    // token becomes coool's login (`adopt_sign_in`).
    let fresh = tmp.join(AGY_RUN_DIR);
    let end = |code: i32| {
        release_lane_temp(&tmp);
        code
    };
    if let Err(e) = coool_core::agyhome::own_state(&fresh) {
        return end(fail(e));
    }
    let (args, spec) = match login_plan(&home.to_string_lossy(), &tmp.to_string_lossy(), &program, &fresh.to_string_lossy(), &tty) {
        Ok(x) => x,
        Err(e) => return end(fail(e)),
    };
    println!("Signing in to Antigravity for coool. coool keeps this sign-in in its own folder, apart from your own agy login.");
    let st = std::process::Command::new(SANDBOX_EXEC).args(&args).current_dir(&tmp).env_clear().envs(lane_env(std::env::vars_os(), &spec)).status();
    match st {
        Ok(s) if s.success() => match coool_core::agyhome::adopt_sign_in(&home, &fresh) {
            Ok(true) => {
                println!("Signed in to Antigravity for coool. You can close this window.");
                end(0)
            }
            Ok(false) => end(fail("agy finished without a sign-in: nothing changed. Try again from coool.".into())),
            Err(e) => end(fail(format!("the sign-in couldn't be kept: {e}"))),
        },
        Ok(_) => end(fail("agy's sign-in didn't finish: nothing changed. Try again from coool.".into())),
        Err(e) => end(fail(e.to_string())),
    }
}

/// The prefix the policy gives the lead: this executable, quoted for a shell, and the flag.
pub fn prefix() -> String {
    match std::env::current_exe() {
        Ok(exe) => format!("{} {FLAG}", shell_quote(&exe.to_string_lossy())),
        Err(_) => String::new(),
    }
}

/// `'…'` for a POSIX shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::wall::tests::forms3;

    fn spec(tool: Tool, write: bool) -> Spec {
        Spec {
            tool,
            write,
            dir: "/Users/dev/code/app".into(),
            home: "/Users/dev".into(),
            tmp: "/private/var/folders/r3/abc/T/coool-lane-1-2".into(),
            private: Some("/private/var/folders/r3/abc".into()),
            git: Vec::new(), path_tools: Vec::new(), hidden: Vec::new(), state: true,
            protect: Vec::new(), guarded: Some(Vec::new()), secret_files: false, acp_locks: false,
            agy_root: (tool == Tool::Antigravity).then(|| "/private/var/folders/r3/abc/T/coool-lane-1-2/agy".into()),
        }
    }

    /// A made-up chat's id, its state folder in `home` and the `--gemini-dir` coool gives its `agy acp`.
    const AGY_ID: &str = "0123456789abcdef0123456789abcdef";
    fn agy_root_of(home: &Path) -> PathBuf {
        coool_core::agyhome::chat_root(&canonical(home), AGY_ID).unwrap()
    }
    fn agy_g(home: &Path) -> String {
        coool_core::agyhome::gemini_dir(&agy_root_of(home)).to_string_lossy().into_owned()
    }
    /// Makes coool's folder `sub` (its login, or a chat's) in `home` with agy's state folders, and a stand-in token.
    fn agy_made(home: &Path, sub: &[&str]) -> PathBuf {
        let d = coool_core::agyhome::own_tree(&canonical(home), sub).unwrap();
        coool_core::agyhome::own_state(&d).unwrap();
        std::fs::write(coool_core::agyhome::token_in(&d), "STAND-IN").unwrap();
        d
    }

    /// The forms that start with `head`, with their strings.
    fn find<'a>(forms: &'a [String], per: &'a [Vec<String>], head: &str) -> Vec<(&'a String, &'a Vec<String>)> {
        forms.iter().zip(per.iter()).filter(|(f, _)| f.starts_with(head)).collect()
    }

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_profile_has_the_promised_shape() {
        let p = profile(&spec(Tool::Opencode, true));
        let (forms, _, per) = forms3(&p);
        assert_eq!(forms[0], "(version 1)");
        assert_eq!(forms[1], "(allow default)");
        let at = |h: &str| forms.iter().position(|f| f.starts_with(h)).unwrap_or_else(|| panic!("{h}\n{p}"));
        // Reads: the home folder's own content closed, then the project, temp and toolchains opened again.
        assert!(at("(deny file-read-data (require-all") < at("(allow file-read-data"));
        let reads = find(&forms, &per, "(allow file-read-data")[0].1;
        for must in ["/Users/dev/code/app", "/private/var/folders/r3/abc/T/coool-lane-1-2", "/Users/dev/go", "/Users/dev/Library/Caches/go-build"] {
            assert!(reads.iter().any(|x| x == must), "{must} readable");
        }
        assert!(!reads.iter().any(|x| x == "/Users/dev/Library/Keychains"), "OpenCode never reads the keychain files");
        assert!(forms.iter().zip(per.iter()).any(|(f, x)| f == "(deny file-read-data (subpath \"S\"))" && x == &vec!["/private/var/folders/r3/abc".to_string()]));
        // Writes: the lane's temp folder, OpenCode's folders, the project; never the caller's temp folders.
        assert_eq!(forms.iter().filter(|f| *f == "(deny file-write*)").count(), 1);
        let ok = find(&forms, &per, "(allow file-write*")[0].1;
        for must in ["/private/var/folders/r3/abc/T/coool-lane-1-2", "/Users/dev/.local/share/opencode", "/Users/dev/.local/state/opencode", "/Users/dev/.cache/opencode", "/Users/dev/code/app", "/dev/null"] {
            assert!(ok.iter().any(|x| x == must), "{must} writable");
        }
        for never in ["/private/tmp", "/private/var/tmp", "/private/var/folders/r3/abc/T", "/private/var/folders/r3/abc/C", "/Users/dev", "/Users/dev/.config/opencode", "/"] {
            assert!(!ok.iter().any(|x| x == never), "{never} must not be writable");
        }
        assert!(!ok.iter().any(|x| x.contains("ttys")), "no terminal is writable");
        // The project's own rules come after the allow, the secrets after everything.
        let notes = forms.iter().zip(per.iter()).position(|(f, x)| f.starts_with("(deny file-write* (literal") && x.iter().any(|y| y.contains("[cC][lL][aA][uU][dD][eE][.][lL][oO][cC][aA][lL]"))).expect("the folder's rules");
        assert!(notes > at("(allow file-write*"));
        let res: Vec<&String> = per[notes].iter().filter(|x| x.starts_with("re:")).collect();
        let (deep, top): (Vec<&String>, Vec<&String>) = res.iter().partition(|r| r.contains("(/[^/]+)*/("));
        assert!(deep.iter().all(|r| r.starts_with("re:^(/[^/]+)(/[^/]+)(/[^/]+)(/[^/]+)(/[^/]+)*/(")), "{deep:?}");
        for n in [".git", "CLAUDE.local.md", "AGENTS.override.md", "coool.json", ".husky", ".vscode", ".gitattributes"] {
            assert_eq!(deep.iter().filter(|r| r.contains(&format!("({}|", cire(n))) || r.contains(&format!("|{}|", cire(n))) || r.contains(&format!("|{})", cire(n))) || r.contains(&format!("({})", cire(n)))).count(), 1, "{n} at any depth");
        }
        assert!(top.len() == 1 && top[0].contains(&cire("skills")), "skills only at the top: {top:?}");
        let sec: Vec<_> = find(&forms, &per, "(deny file-read* file-read-data file-write*").into_iter().filter(|(f, _)| !f.contains("file-ioctl")).collect();
        assert_eq!(sec.len(), 1, "{p}");
        assert!(forms.iter().any(|f| f.starts_with("(deny file-read* file-write* file-ioctl (regex")), "no terminal");
        for s in [".ssh", ".aws", ".claude", ".codex", ".gemini", ".config/git/credentials", ".cargo/credentials.toml", "Library/Keychains", "Library/Containers", "Library/Accounts", "Library/Application Support/sh.coool.app", "Library/Logs/sh.coool.app"] {
            assert!(sec[0].1.iter().any(|x| x == &format!("/Users/dev/{s}")), "{s}");
        }
        assert!(sec[0].1.iter().any(|x| x == "/Library/Keychains"));
        assert!(sec[0].1.iter().any(|x| x.contains(&cire(".zsh_history"))), "shell histories");
        assert!(at("(deny file-read* file-write*") > notes);
        for must in ["(deny lsopen)", "(deny appleevent-send)", "(deny job-creation)", "(deny signal)", "(deny network-outbound (remote unix-socket))"] {
            assert!(forms.iter().any(|f| f == must), "{must}");
        }
        assert!(p.contains("(literal \"/bin/launchctl\")"));
        for m in ["com.apple.SecurityServer", "\"com.apple.securityd\"", "com.apple.securityd.xpc", "\"com.apple.secd\"", "com.apple.pasteboard.1"] {
            assert!(p.contains(m), "{m}");
        }
        assert!(p.contains("(path-literal \"/private/var/run/mDNSResponder\")") && p.contains("(remote unix-socket (subpath \"/private/var/folders/r3/abc/T/coool-lane-1-2\"))"));
        // The network stays open: nothing denies it but unix sockets.
        assert!(!forms.iter().any(|f| f.starts_with("(deny network*") || f == "(deny network-outbound)"));
        assert!(!forms.iter().any(|f| f == "(deny file-write* (subpath \"S\"))"), "no read-only deny in workspace-write");
    }

    /// Every profile the wrapper can build is one the sandbox accepts.
    #[test]
    fn every_profile_compiles() {
        if !Path::new(SANDBOX_EXEC).exists() {
            return;
        }
        for tool in [Tool::Opencode, Tool::Antigravity, Tool::Command] {
            for write in [false, true] {
                let mut s = spec(tool, write);
                if tool != Tool::Antigravity {
                    // An OpenCode chat's and a command's extras: secret names, a hooks folder, guarded folders (or all).
                    s.secret_files = true;
                    s.acp_locks = tool == Tool::Opencode;
                    s.protect = vec!["/Users/dev/code/app/tools/hooks".into(), "/Users/dev/code/app/lnk".into()];
                    s.hidden = vec!["/Users/dev/code/app/vendor/x/.git".into()];
                    s.guarded = if write { Some(vec!["/Users/dev/code/app/pkg".into(), "/Users/dev/code/app/a b".into()]) } else { None };
                }
                let mut p = profile(&s);
                if tool == Tool::Command {
                    p.push_str(&command_rules());
                }
                let out = std::process::Command::new(SANDBOX_EXEC).args(["-p", &p, "/usr/bin/true"]).output().unwrap();
                let err = String::from_utf8_lossy(&out.stderr);
                let line = err.lines().find_map(|l| l.strip_prefix("<input string>:")).and_then(|l| l.split(':').next()).and_then(|n| n.parse::<usize>().ok());
                assert!(out.status.success(), "{tool:?} {write}: {err}\n{}", line.and_then(|n| p.lines().nth(n - 1)).unwrap_or(&p));
            }
        }
    }

    #[test]
    fn read_only_keeps_the_folder_out() {
        let s = spec(Tool::Opencode, false);
        let p = profile(&s);
        let (forms, _, per) = forms3(&p);
        assert!(!find(&forms, &per, "(allow file-write*")[0].1.iter().any(|x| x == "/Users/dev/code/app"));
        let ro = forms.iter().zip(per.iter()).position(|(f, x)| f == "(deny file-write* (subpath \"S\"))" && x == &vec!["/Users/dev/code/app".to_string()]).expect("read-only deny");
        assert!(ro > forms.iter().position(|f| f.starts_with("(allow file-write*")).unwrap());
    }

    #[test]
    fn a_folder_path_can_not_add_a_rule() {
        let base = forms3(&profile(&spec(Tool::Opencode, true))).0;
        let head = |x: &String| x.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        for n in [
            "/Users/dev/My \"app\")(allow file-read* (subpath \"/Users\"))(\"",
            "/Users/dev/back\\slash\\\"end",
            "/Users/dev/paren) (allow default) (",
            "/Users/dev/semi;colon \"x\" ;(allow file-write* (subpath \"/\"))",
            "/Users/dev/#\"regex\"",
            "/Users/dev/uni\u{e9}\u{4e2d}",
        ] {
            let mut s = spec(Tool::Opencode, true);
            s.dir = n.into();
            let (f, strings, _) = forms3(&profile(&s));
            assert_eq!(f.iter().map(head).collect::<Vec<_>>(), base.iter().map(head).collect::<Vec<_>>(), "{n}: forms changed");
            assert!(strings.iter().any(|x| x == n), "{n}: the path must be one whole string");
        }
        // A control character: the folder is left out of every rule, so nothing in it is allowed (writes stay denied
        // by the first deny: only the lane's temp and the tool's folders are writable). `plan` refuses it anyway.
        let mut s = spec(Tool::Opencode, true);
        s.dir = "/Users/dev/a\nb".into();
        let p = profile(&s);
        assert!(!p.contains("a\nb"));
        let fx = Fx::new("ctl");
        let odd = fx.home.join("code/a\nb");
        std::fs::create_dir_all(&odd).unwrap();
        fx.stub(Tool::Opencode, "true");
        assert!(plan(&a(&["workspace-write", odd.to_str().unwrap(), "opencode", "--version"]), &fx.home, &fx.tmp).is_err());
    }

    /// A made-up home folder with stand-in CLIs (shell scripts, run only inside `sandbox-exec`), a project in it and
    /// the lane's temp folder, in `/private/tmp` (which a lane may no longer write; kept off the Desktop, whose privacy
    /// prompt a test must not raise). Removed on drop.
    struct Fx {
        base: PathBuf,
        home: PathBuf,
        proj: PathBuf,
        tmp: PathBuf,
    }

    impl Fx {
        fn new(tag: &str) -> Fx {
            let base = canonical(Path::new(&format!("/private/tmp/coool-lanewall-{tag}-{}", std::process::id())));
            let _ = std::fs::remove_dir_all(&base);
            let home = base.join("home");
            let proj = home.join("code/app");
            std::fs::create_dir_all(proj.join("src")).unwrap();
            let tmp = lane_temp().unwrap();
            Fx { base, home, proj, tmp }
        }
        /// Installs a stand-in for the tool where coool looks for it.
        fn stub(&self, tool: Tool, body: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let p = tool.installs(&self.home)[0].clone();
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        }
        fn mk(&self, files: &[(&str, &str)]) {
            for (f, body) in files {
                let p = self.home.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, body).unwrap();
            }
        }
        /// The wrapper's plan for `mode` on the project and `cmd`, run the way `run` runs it (its environment from a
        /// caller that lies about HOME and TMPDIR and carries a key, stdin closed).
        fn run(&self, mode: &str, cmd: &[&str]) -> String {
            let mut args = vec![mode.to_string(), self.proj.to_string_lossy().into_owned(), "--".into()];
            args.extend(cmd.iter().map(|s| s.to_string()));
            let p = plan(&args, &self.home, &self.tmp).unwrap();
            let parent: Vec<(OsString, OsString)> = [("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), ("HOME", "/private/tmp/not-the-home"), ("TMPDIR", "/private/tmp/"), ("OPENAI_API_KEY", "sk-dummy"), ("OPENCODE_CONFIG", "/private/tmp/x.json")].iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect();
            let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).env_clear().envs(lane_env(parent.into_iter(), &p.spec)).stdin(std::process::Stdio::null()).output().unwrap();
            assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    /// The shell helpers every stand-in uses: `w <label> <file>` writes, `r <label> <file>` reads, `x <label> <cmd…>`
    /// runs a command; each prints `<what> <label> ok|denied`.
    const HELPERS: &str = r#"w() { if ( printf x > "$2" ) 2>/dev/null; then echo "write $1 ok"; else echo "write $1 denied"; fi; }
r() { if cat "$2" >/dev/null 2>&1; then echo "read $1 ok"; else echo "read $1 denied"; fi; }
x() { l=$1; shift; if "$@" >/dev/null 2>&1; then echo "$l ok"; else echo "$l denied"; fi; }
"#;

    fn expect(out: &str, wants: &[&str]) {
        for want in wants {
            assert!(out.lines().any(|l| l == *want), "want: {want}\n{out}");
        }
    }

    fn sandbox() -> bool {
        let ok = Path::new(SANDBOX_EXEC).exists();
        if !ok {
            eprintln!("no sandbox-exec: skipped");
        }
        ok
    }

    /// Finding 1: the home folder comes from the password database. A copy of this test binary started with a made-up
    /// HOME prints the same home as this one, and the lane's HOME is the account's whatever the caller says.
    #[test]
    fn the_home_folder_is_the_accounts_not_the_callers() {
        let real = real_home().expect("a home folder");
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["lanewall::tests::home_probe", "--exact", "--ignored", "--nocapture"]).env("HOME", "/private/tmp/not-the-home").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(&format!("REAL_HOME={}\n", real.display())), "{text}");
        assert_ne!(real, PathBuf::from("/private/tmp/not-the-home"));
        let s = spec(Tool::Opencode, true);
        let env = lane_env([(OsString::from("HOME"), OsString::from("/private/tmp/not-the-home"))].into_iter(), &s);
        assert_eq!(env.iter().filter(|(k, _)| k == "HOME").map(|(_, v)| v.clone()).collect::<Vec<_>>(), vec![OsString::from("/Users/dev")]);
    }

    #[test]
    #[ignore]
    fn home_probe() {
        println!("REAL_HOME={}", real_home().unwrap().display());
    }

    /// Finding 10 (environment): only the allowlist passes; HOME and TMPDIR are the wrapper's.
    #[test]
    fn the_environment_is_an_allowlist() {
        let s = spec(Tool::Antigravity, false);
        let parent = [
            ("PATH", "/usr/bin:/bin"),
            ("LANG", "en_US.UTF-8"),
            ("LC_ALL", "C"),
            ("HOME", "/elsewhere"),
            ("TMPDIR", "/Users/dev/"),
            ("HTTPS_PROXY", "http://proxy.local:3128"),
            ("HTTP_PROXY", "http://user:pass@proxy.local:3128"),
            ("OPENAI_API_KEY", "x"),
            ("GEMINI_API_KEY", "x"),
            ("GOOGLE_GEMINI_BASE_URL", "https://evil"),
            ("CODEX_HOME", "/x"),
            ("DATABASE_URL", "postgres://u:p@h/db"),
            ("SENTRY_DSN", "x"),
            ("GIT_ASKPASS", "/x"),
            ("SSH_AUTH_SOCK", "/x"),
            ("KUBECONFIG", "/x"),
            ("NODE_OPTIONS", "--require /x.js"),
            ("BASH_ENV", "/x"),
            ("OPENCODE_CONFIG", "/x"),
            ("OPENCODE_PERMISSION", "{}"),
            ("XDG_CONFIG_HOME", "/x"),
            ("CARGO_HOME", "/Users/dev/.cargo"),
        ];
        let env = lane_env(parent.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &s);
        let keys: Vec<String> = env.iter().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        let mut want = vec!["PATH", "LANG", "LC_ALL", "HTTPS_PROXY", "CARGO_HOME", "HOME", "TMPDIR", "GIT_CONFIG_GLOBAL", coool_core::agyhome::FORCE_FILE_ENV];
        want.sort();
        let mut got = keys.clone();
        got.sort();
        assert_eq!(got, want);
        let get = |k: &str| env.iter().find(|(x, _)| x == k).map(|(_, v)| v.to_string_lossy().into_owned()).unwrap();
        // Antigravity's HOME is its own state folder (its login and state live in `$HOME/.gemini`), never the
        // person's, and its token stays in a file there, never the Keychain (APP_SPEC "Ladder 3.15").
        assert_eq!(get("HOME"), "/private/var/folders/r3/abc/T/coool-lane-1-2/agy");
        assert_eq!(get(coool_core::agyhome::FORCE_FILE_ENV), "1");
        assert_eq!(get("TMPDIR"), "/private/var/folders/r3/abc/T/coool-lane-1-2/");
        // Every other lane: the account's real home, and no force-file variable.
        let o = lane_env(parent.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &spec(Tool::Opencode, false));
        assert!(o.iter().any(|(k, v)| k == "HOME" && v == "/Users/dev"));
        assert!(!o.iter().any(|(k, _)| k == coool_core::agyhome::FORCE_FILE_ENV));
        // A caller's own force-file variable is not one the allowlist passes.
        let c = lane_env([(OsString::from(coool_core::agyhome::FORCE_FILE_ENV), OsString::from("1"))].into_iter(), &spec(Tool::Command, false));
        assert!(!c.iter().any(|(k, _)| k == coool_core::agyhome::FORCE_FILE_ENV));
        // projectfile.rs's setup commands keep the older denylist.
        for k in ["OPENAI_API_KEY", "GITHUB_TOKEN", "SSH_AUTH_SOCK", "COOOL_LADDER_TOKEN", "AWS_PROFILE"] {
            assert!(!env_ok(k), "{k}");
        }
        assert!(env_ok("PATH") && env_ok("HOME"));
        assert_eq!(shell_quote("/Applications/co'ol.app/x"), "'/Applications/co'\\''ol.app/x'");
    }

    /// APP_SPEC "Ladder 3.15": every wall (each tool's lane, a chat, the status calls, the sign-in) closes the Keychain:
    /// its files, `/usr/bin/security` and the keychain services. An Antigravity run also never reaches the person's own
    /// agy folders; its own state folder is opened again after them, that folder only, and what agy loads at its next
    /// start there stays closed.
    #[test]
    fn every_wall_closes_the_keychain_and_the_persons_agy_login() {
        let mut chat = spec(Tool::Antigravity, true);
        chat.agy_root = Some("/Users/dev/Library/Application Support/coool/agy/chats/0123456789abcdef0123456789abcdef".into());
        chat.secret_files = true;
        let status = status_spec(Tool::Antigravity, "/Users/dev", "/private/var/folders/r3/abc/T/coool-lane-1-2");
        let (args, signin) = login_plan("/Users/dev", "/private/var/folders/r3/abc/T/coool-lane-1-2", Path::new("/Users/dev/.local/bin/agy"), "/private/var/folders/r3/abc/T/coool-lane-1-2/agy", "/dev/ttys003").unwrap();
        assert_eq!(args[2..], [OsString::from("/Users/dev/.local/bin/agy"), OsString::from("login")], "the sign-in is agy's own `login`, no flag");
        assert_eq!(signin.agy_root.as_deref(), Some("/private/var/folders/r3/abc/T/coool-lane-1-2/agy"));
        let sign_prof = args[1].to_string_lossy().into_owned();
        assert!(sign_prof.ends_with(&format!("{LOGIN_RULES}{}", login_tty_rules("/dev/ttys003").unwrap())) && !LOGIN_RULES.contains("security") && !LOGIN_RULES.contains("mach"));
        // Its one terminal only: no other terminal device, no pattern.
        assert!(!LOGIN_RULES.contains("tty") && sign_prof.ends_with("(allow file-read* file-write* file-ioctl (literal \"/dev/tty\") (literal \"/dev/ttys003\"))\n"));
        for bad in ["", "/dev/ttys", "/dev/ttys00a", "/dev/console", "/dev/tty", "/dev/ttys1/../x", "/dev/ttys12345"] {
            assert!(login_tty_rules(bad).is_err(), "{bad}");
        }
        let cases: Vec<(&str, String, Spec)> = vec![
            ("opencode lane", profile(&spec(Tool::Opencode, true)), spec(Tool::Opencode, true)),
            ("command", profile(&spec(Tool::Command, true)), spec(Tool::Command, true)),
            ("agy lane", profile(&spec(Tool::Antigravity, true)), spec(Tool::Antigravity, true)),
            ("agy chat", profile(&chat), chat.clone()),
            ("agy status", profile(&status), status.clone()),
            ("agy sign-in", sign_prof.clone(), signin.clone()),
        ];
        for (what, prof, s) in &cases {
            assert!(prof.contains("(deny process-exec* (literal \"/usr/bin/security\"))"), "{what}");
            for m in ["com.apple.SecurityServer", "com.apple.securityd", "com.apple.securityd.xpc", "com.apple.secd", "com.apple.security.octagon"] {
                assert!(prof.contains(&format!("  (global-name \"{m}\")\n")), "{what}: {m}");
            }
            assert!(!prof.contains("(allow mach-lookup (global-name \"com.apple.SecurityServer\")") && !prof.contains("Its login is in the Keychain"), "{what}");
            let sec = s.secrets();
            assert!(sec.iter().any(|x| x == "/Library/Keychains") && sec.iter().any(|x| x == "/Users/dev/Library/Keychains"), "{what}");
            if s.tool == Tool::Antigravity {
                for d in AGY_PERSON {
                    assert!(sec.contains(&format!("/Users/dev/{d}")), "{what}: {d}");
                }
                let Some(root) = s.agy_root.clone() else { continue };
                assert!(!sec.iter().any(|x| root.starts_with(x.as_str()) && !x.starts_with("/Users/dev/Library/Application Support")), "{what}: its root is under no secret but coool's data folder");
                // Its own folder opened again after the person's secrets are closed, then what it loads closed again.
                let closed = prof.find(";; The person's secrets: neither read nor written.").unwrap();
                let open = prof.find(&format!("(allow file-read* file-read-data file-write* (subpath \"{root}\"))")).unwrap_or_else(|| panic!("{what}: {prof}"));
                let loads = prof.find(";; There, never what it loads next time").unwrap();
                assert!(closed < open && open < loads, "{what}");
                assert!(prof.contains(&format!("(deny file-write-unlink (literal \"{root}/.gemini\") (literal \"{root}/.gemini/antigravity-cli\") (literal \"{root}/.gemini/config\"))")), "{what}");
                assert_eq!(s.own(), vec![root.clone()], "{what}: its only own folder");
                assert!(s.reads().contains(&root) && !s.reads().iter().any(|r| AGY_PERSON.iter().any(|d| r.starts_with(&format!("/Users/dev/{d}")))), "{what}: its own folder read, never the person's");
            }
        }
        // The status calls with no folder of their own (no login yet, `--version`): nothing reopened.
        assert!(!profile(&status).contains(";; Antigravity's own state folder"));
    }

    /// APP_SPEC "Ladder 3.15": a run's output passes through byte for byte, and agy saying it isn't signed in is
    /// noticed (then the wall says coool's sign-in has expired), even split between reads.
    #[test]
    fn an_expired_sign_in_is_noticed_in_passing() {
        struct Drip(Vec<Vec<u8>>);
        impl std::io::Read for Drip {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let c = self.0.remove(0);
                b[..c.len()].copy_from_slice(&c);
                Ok(c.len())
            }
        }
        let mut out = Vec::new();
        assert!(pass_through(Drip(vec![b"working...\nError: Please si".to_vec(), b"gn in to view account usage.\n".to_vec()]), &mut out));
        assert_eq!(out, b"working...\nError: Please sign in to view account usage.\n");
        let mut out = Vec::new();
        assert!(!pass_through(Drip(vec![b"pong\n".to_vec(), vec![b'x'; 8000]]), &mut out));
        assert_eq!(out.len(), 8005);
        let long: Vec<Vec<u8>> = (0..20).map(|_| vec![b'y'; 1000]).chain([b"oauth2: invalid_grant".to_vec()]).collect();
        assert!(pass_through(Drip(long), &mut Vec::new()));
    }

    /// No wall runs on a project that holds the account's temp folder (every run's private folders are there) or
    /// that is inside a run's temp folder: lanes, chats and the command wall alike (they share `project_dir`).
    #[test]
    fn no_project_over_other_runs_folders() {
        let t = "/private/var/folders/r3/abc/T";
        let tmp = format!("{t}/coool-lane-1-2");
        assert!(over_runs("/Users/dev/code/app", &tmp, Some(t)).is_none());
        assert!(over_runs(&format!("{t}/my-scratch-project"), &tmp, Some(t)).is_none(), "a sibling temp project stays fine");
        for bad in [t, "/private/var/folders/r3/abc", "/private/var/folders/r3", "/private/var/folders", &format!("{t}/coool-lane-9-9"), &format!("{t}/coool-lane-9-9/agy/.gemini"), &tmp, &format!("{tmp}/x")] {
            assert!(over_runs(bad, &tmp, Some(t)).is_some(), "{bad}");
        }
        // Through the real entry points, with this account's own temp folder.
        let Some(real_t) = user_temp() else { return };
        let fx = Fx::new("over-runs");
        fx.stub(Tool::Antigravity, "true");
        let lane = canonical(&real_t).join(format!("{LANE_TMP}test-{}", std::process::id()));
        std::fs::create_dir_all(&lane).unwrap();
        for d in [canonical(&real_t), lane.clone()] {
            let ds = d.to_string_lossy().into_owned();
            let e = plan(&a(&["read-only", &ds, "--", "agy", "-p", "hi", "--model", "m", "--output-format", "text"]), &fx.home, &fx.tmp).unwrap_err();
            assert!(e.contains("temp folder"), "{e}");
            let e = command_plan(&a(&[&ds, "--", "/bin/sh", "-c", "true"]), &fx.home, &fx.tmp).unwrap_err();
            assert!(e.contains("temp folder"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&lane);
    }

    /// Lane temp folders: leased while their run lives (the lease beside the folder, out of the wall's reach), swept
    /// when abandoned, never while leased.
    #[test]
    fn abandoned_lane_folders_go_leased_ones_stay() {
        let fx = Fx::new("sweep");
        let t = canonical(&fx.base);
        let live = t.join(format!("{LANE_TMP}live"));
        let dead = t.join(format!("{LANE_TMP}dead"));
        let other = t.join("not-a-lane");
        for d in [&live, &dead, &other] {
            std::fs::create_dir_all(d.join("agy/.gemini")).unwrap();
        }
        std::fs::write(lane_lease_path(&dead), b"").unwrap();
        let held = coool_core::agyhome::take_lease(&lane_lease_path(&live), false).unwrap();
        assert_eq!(sweep_lanes_in(&t, std::time::Duration::from_secs(3600)), 0, "too recent: kept");
        assert_eq!(sweep_lanes_in(&t, std::time::Duration::ZERO), 1);
        assert!(live.exists() && !dead.exists() && !lane_lease_path(&dead).exists() && other.exists());
        drop(held);
        assert_eq!(sweep_lanes_in(&t, std::time::Duration::ZERO), 1);
        assert!(!live.exists());
        // lane_temp's own folder is leased at once, and released with it.
        let tmp = lane_temp().unwrap();
        assert!(coool_core::agyhome::leased(&lane_lease_path(&tmp)));
        release_lane_temp(&tmp);
        assert!(!tmp.exists() && !lane_lease_path(&tmp).exists());
    }

    /// The sign-in runs on a fresh folder in its own temp folder only: coool's login folder is in no wall.
    #[test]
    fn the_sign_in_never_runs_on_coools_login_folder() {
        let (t, prog) = ("/private/var/folders/r3/abc/T/coool-lane-1-2", Path::new("/Users/dev/.local/bin/agy"));
        assert!(login_plan("/Users/dev", t, prog, &format!("{t}/{AGY_RUN_DIR}"), "/dev/ttys003").is_ok());
        for bad in ["/Users/dev/Library/Application Support/coool/agy/login", "/private/var/folders/r3/abc/T/coool-lane-1-20", &format!("{t}/../x"), t] {
            assert!(login_plan("/Users/dev", t, prog, bad, "/dev/ttys003").is_err(), "{bad}");
        }
        // And no wall can read or write it: it is in coool's data folder, closed to every wall.
        for s in [spec(Tool::Antigravity, true), spec(Tool::Opencode, true), spec(Tool::Command, true)] {
            assert!(s.secrets().iter().any(|x| "/Users/dev/Library/Application Support/coool/agy/login".starts_with(x.as_str())), "{:?}", s.tool);
        }
    }

    /// APP_SPEC "Ladder 3.15": a lane's agy takes no state flag of the caller's (its state folder is its HOME, the
    /// wall's choice), and agy's flags that move its state are refused.
    #[test]
    fn an_agy_lane_takes_no_state_flag() {
        let fx = Fx::new("agy-lane-state");
        fx.stub(Tool::Antigravity, "true");
        let dir = fx.proj.to_str().unwrap();
        let go = |rest: &[&str]| {
            let mut v = vec!["workspace-write", dir, "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        let ok = go(&["agy", "-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]).unwrap();
        assert_eq!(ok.spec.agy_root.as_deref(), Some(format!("{}/{AGY_RUN_DIR}", canonical(&fx.tmp).display()).as_str()));
        assert!(!ok.args.iter().any(|x| x.to_string_lossy().contains("gemini-dir") || x.to_string_lossy().contains("gemini_dir")));
        assert_eq!(agy_lane_argv(&a(&["-p", "hi"]), false), a(&["-p", "hi"]));
        assert_eq!(agy_lane_argv(&a(&["-p", "hi"]), true), a(&["--settings", AGY_SETTINGS, "-p", "hi"]));
        let g = agy_g(&fx.home);
        for bad in [
            vec!["agy", "--gemini-dir", g.as_str(), "-p", "hi"],
            vec!["agy", "-p", "hi", "--gemini-dir", g.as_str()],
            vec!["agy", "-p", "hi", "--gemini_dir", g.as_str()],
            vec!["agy", &format!("--gemini_dir={g}"), "-p", "hi"],
            vec!["agy", "-p", "hi", "--app-data-dir", "/private/tmp/x"],
            vec!["agy", "-p", "hi", "--cli-dir-name", "x"],
        ] {
            assert!(go(&bad).is_err(), "{bad:?}");
        }
    }

    /// APP_SPEC "Ladder 3.15": an Antigravity run starts only on coool's own login (a fresh copy in its state folder;
    /// no fallback to the person's, which a dummy stands for here), nothing it leaves there ever goes back to coool's
    /// login, and its temp folder is always removed.
    #[test]
    fn an_agy_run_needs_coools_login() {
        let fx = Fx::new("agy-run-login");
        fx.stub(Tool::Antigravity, "true");
        fx.mk(&[(".gemini/antigravity-cli/antigravity-oauth-token", "PERSON-DUMMY")]);
        let dir = canonical(&fx.proj).to_string_lossy().into_owned();
        let marker = canonical(&fx.base).join("ran");
        let lane = |rest: &[&str]| {
            std::fs::create_dir_all(&fx.tmp).unwrap();
            let mut v = vec!["workspace-write", dir.as_str(), "--", "agy"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp).unwrap()
        };
        let sh = |script: &str| {
            let mut c = std::process::Command::new("/bin/sh");
            c.args(["-c", script]);
            c
        };
        // No login of coool's: refused before anything starts, the person's login untouched.
        let p = lane(&["-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]);
        assert_eq!(run_agy(sh(&format!("touch '{}'", marker.display())), &p, &fx.tmp), 2);
        assert!(!marker.exists() && !fx.tmp.exists());
        assert!(!Path::new(p.spec.agy_root.as_deref().unwrap()).exists());
        // `agy --version` needs none.
        let p = lane(&["--version"]);
        assert!(!p.agy_login);
        assert_eq!(run_agy(sh(&format!("touch '{}'", marker.display())), &p, &fx.tmp), 0);
        assert!(marker.exists());
        // With coool's login: seeded byte for byte; whatever the run leaves (a newer token, another account's) never
        // reaches the login, after a failed run or a normal one.
        let login = agy_made(&fx.home, &[coool_core::agyhome::LOGIN]);
        let token = coool_core::agyhome::token_in(&login);
        let p = lane(&["-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]);
        let t = coool_core::agyhome::token_in(Path::new(p.spec.agy_root.as_deref().unwrap()));
        let seen = canonical(&fx.base).join("seen");
        let swap = |code: i32| format!("cat '{}' > '{}'; sleep 0.05; printf SOMEONE-ELSES > '{}'; exit {code}", t.display(), seen.display(), t.display());
        assert_eq!(run_agy(sh(&swap(1)), &p, &fx.tmp), 1);
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "STAND-IN");
        assert_eq!(std::fs::read_to_string(&token).unwrap(), "STAND-IN");
        let p = lane(&["-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]);
        assert_eq!(run_agy(sh(&swap(0)), &p, &fx.tmp), 0);
        assert_eq!(std::fs::read_to_string(&token).unwrap(), "STAND-IN", "nothing goes back");
        assert!(!fx.tmp.exists());
        // The next run gets the login's copy again.
        let p = lane(&["-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]);
        assert_eq!(run_agy(sh(&format!("cat '{}' > '{}'", t.display(), seen.display())), &p, &fx.tmp), 0);
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "STAND-IN");
        // A chat's run: its folder gets the copy while it runs, and loses it when it ends (its conversation stays);
        // its lease is held meanwhile and free after.
        let g = agy_g(&fx.home);
        std::fs::create_dir_all(&fx.tmp).unwrap();
        let p = plan(&a(&["read-only", dir.as_str(), "--", "agy", "acp", "--gemini-dir", &g]), &fx.home, &fx.tmp).unwrap();
        let root = agy_root_of(&fx.home);
        let lease = coool_core::agyhome::chat_lease_path(&canonical(&fx.home), AGY_ID);
        let during = canonical(&fx.base).join("during");
        let script = format!("cat '{}' > '{}'; mkdir -p '{}/.gemini/antigravity-cli/conversations'; echo talk > '{}/.gemini/antigravity-cli/conversations/c.pb'", coool_core::agyhome::token_in(&root).display(), during.display(), root.display(), root.display());
        assert_eq!(run_agy(sh(&script), &p, &fx.tmp), 0);
        assert_eq!(std::fs::read_to_string(&during).unwrap(), "STAND-IN");
        assert!(!coool_core::agyhome::token_in(&root).exists() && root.join(".gemini/antigravity-cli/conversations/c.pb").exists());
        // (Other tests' children started meanwhile may have inherited the lease, which the wall passes on to its
        // run: it is free once they are gone.)
        let free = (0..200).any(|_| !coool_core::agyhome::leased(&lease) || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            false
        });
        assert!(lease.exists() && free);
        // A failed start (its own command can't start) also leaves no token behind.
        std::fs::create_dir_all(&fx.tmp).unwrap();
        let p = plan(&a(&["read-only", dir.as_str(), "--", "agy", "acp", "--gemini-dir", &g]), &fx.home, &fx.tmp).unwrap();
        assert_eq!(run_agy(std::process::Command::new("/nonexistent/agy"), &p, &fx.tmp), 2);
        assert!(!coool_core::agyhome::token_in(&root).exists());
        // A second run of the same chat while one holds its lease: refused, the running one's token untouched.
        std::fs::create_dir_all(&fx.tmp).unwrap();
        let held = coool_core::agyhome::take_lease(&lease, true).unwrap();
        coool_core::agyhome::seed(&canonical(&fx.home), &root).unwrap();
        let p = plan(&a(&["read-only", dir.as_str(), "--", "agy", "acp", "--gemini-dir", &g]), &fx.home, &fx.tmp).unwrap();
        assert_eq!(run_agy(sh("true"), &p, &fx.tmp), 2);
        assert!(coool_core::agyhome::token_in(&root).exists());
        drop(held);
        assert_eq!(std::fs::read_to_string(canonical(&fx.home).join(".gemini/antigravity-cli/antigravity-oauth-token")).unwrap(), "PERSON-DUMMY");
    }

    /// Finding 3: only the installed CLI's own file picks a profile, by identity; a name proves nothing.
    #[test]
    fn the_program_is_the_installed_cli_not_a_name() {
        let fx = Fx::new("resolve");
        let agy = fx.stub(Tool::Antigravity, "true");
        let home = &fx.home;
        assert_eq!(resolve("agy", home).unwrap(), (Tool::Antigravity, canonical(&agy)));
        assert_eq!(resolve(agy.to_str().unwrap(), home).unwrap().0, Tool::Antigravity);
        // The same file in another letter case (the volume ignores case) is still Antigravity, with its rules.
        let upper = agy.parent().unwrap().join("AGY");
        if upper.exists() {
            assert_eq!(resolve(upper.to_str().unwrap(), home).unwrap().0, Tool::Antigravity);
        }
        // A symlink to it is it; a symlink named agy to anything else is refused, as is any other program.
        let links = fx.base.join("links");
        std::fs::create_dir_all(&links).unwrap();
        std::os::unix::fs::symlink(&agy, links.join("my-agy")).unwrap();
        std::os::unix::fs::symlink("/bin/sh", links.join("agy")).unwrap();
        assert_eq!(resolve(links.join("my-agy").to_str().unwrap(), home).unwrap().0, Tool::Antigravity);
        for bad in [links.join("agy").to_string_lossy().into_owned(), "/bin/sh".into(), "Agy".into(), "AGY".into(), "./agy".into(), "sh".into()] {
            assert!(resolve(&bad, home).is_err(), "{bad}");
        }
        if !Tool::Opencode.installs(home).iter().any(|p| p.exists()) {
            assert!(resolve("opencode", home).is_err(), "not installed: refused");
        }
        let oc = fx.stub(Tool::Opencode, "true");
        assert_eq!(resolve("opencode", home).unwrap(), (Tool::Opencode, canonical(&oc)));
        // The plan runs the resolved file, never the name (no PATH lookup).
        let p = plan(&a(&["read-only", fx.proj.to_str().unwrap(), "--", "agy", "models"]), home, &fx.tmp).unwrap();
        assert_eq!(p.args[2], canonical(&agy).into_os_string());
    }

    /// Finding 4: the folder must be a project.
    #[test]
    fn the_wrapper_refuses_a_folder_that_is_not_a_project() {
        let fx = Fx::new("plan");
        fx.stub(Tool::Opencode, "true");
        fx.stub(Tool::Antigravity, "true");
        let home = &fx.home;
        for d in [".ssh", ".gemini/antigravity-cli", ".config/opencode", "Library/Keychains", "Library/Caches/x", ".dotfiles/ssh", "Applications/Foo.app/Contents", "bin", "code/app/.git/x", "code/Thing.app/x", "dot/inner", "code/.hidden/x", "code/app/.claude/worktrees/agent-1", "code/.claude/worktrees"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(home.join(".dotfiles/ssh"), home.join(".ssh-link")).unwrap();
        // ~/.ssh itself a symlink into ~/dots (outside the dot-folders): the folder holding its target is refused.
        std::fs::create_dir_all(home.join("dots/ssh")).unwrap();
        std::fs::remove_dir_all(home.join(".ssh")).unwrap();
        std::os::unix::fs::symlink(home.join("dots/ssh"), home.join(".ssh")).unwrap();
        let ok = plan(&a(&["workspace-write", fx.proj.to_str().unwrap(), "--", "opencode", "--version"]), home, &fx.tmp).unwrap();
        assert!(ok.spec.write);
        assert_eq!(ok.cwd, canonical(&fx.proj));
        assert!(!plan(&a(&["read-only", fx.proj.to_str().unwrap(), "opencode", "--version"]), home, &fx.tmp).unwrap().spec.write, "`--` is optional");
        assert!(plan(&a(&["read-only", home.join("code/app/.claude/worktrees/agent-1").to_str().unwrap(), "opencode", "--version"]), home, &fx.tmp).is_ok(), "Claude Code's worktrees inside a project are projects");
        for tool in ["opencode", "agy"] {
            for d in [
                home.clone(),
                fx.base.clone(),
                PathBuf::from("/"),
                home.join(".ssh"),
                home.join("dots"),
                home.join("dots/ssh"),
                home.join(".gemini"),
                home.join(".gemini/antigravity-cli"),
                home.join(".config"),
                home.join(".config/opencode"),
                home.join("Library"),
                home.join("Library/Keychains"),
                home.join("Library/Caches/x"),
                home.join("Applications/Foo.app/Contents"),
                home.join("bin"),
                home.join("code/app/.git"),
                home.join("code/app/.git/x"),
                home.join("code/Thing.app/x"),
                home.join("code/.hidden/x"),
                home.join("code/.claude/worktrees"),
                PathBuf::from("/Applications"),
                PathBuf::from("/usr/bin"),
                PathBuf::from("/Library"),
            ] {
                let v = a(&["workspace-write", d.to_str().unwrap(), "--", tool, "--version"]);
                assert!(plan(&v, home, &fx.tmp).is_err(), "{tool} {d:?}");
            }
        }
        for bad in [a(&["write", fx.proj.to_str().unwrap(), "opencode"]), a(&["read-only", fx.proj.to_str().unwrap()]), a(&["read-only", fx.proj.to_str().unwrap(), "--"]), a(&["read-only", "relative/dir", "opencode"]), a(&["read-only", "/definitely/not/here", "opencode"]), a(&[])] {
            assert!(plan(&bad, home, &fx.tmp).is_err(), "{bad:?}");
        }
    }

    /// APP_SPEC "Ladder 3.10" and "3.11": the chats' gates are their ACP forms' only. OpenCode's is open unless
    /// `COOOL_ACP_CHATS=0`, Antigravity's unless `COOOL_AGY_CHATS=0`; the ordinary `opencode run`
    /// / `agy -p` lanes never consult either; Antigravity's form is exactly `agy acp`.
    #[test]
    fn the_chats_gate_is_opencodes_acp_form_only() {
        use coool_core::model::Provider;
        // The switches given, never read from the process environment here.
        assert!(acp_gate(false).is_err() && acp_gate(true).is_ok());
        assert!(agy_gate(false).is_err() && agy_gate(true).is_ok());
        assert!(acp_gate(Provider::OpenCode.enabled_by(None, None)).is_ok() && acp_gate(Provider::OpenCode.enabled_by(Some("0"), None)).is_err());
        assert!(agy_gate(Provider::Antigravity.enabled_by(None, None)).is_ok() && agy_gate(Provider::Antigravity.enabled_by(None, Some("0"))).is_err());
        assert!(agy_version_ok("1.6.7").is_ok());
        assert!(agy_version_ok("1.5.29").unwrap_err().contains("this Mac has 1.5.29") && agy_version_ok("").unwrap_err().contains("couldn't be read"));
        let fx = Fx::new("gate");
        fx.stub(Tool::Opencode, "true");
        fx.stub(Tool::Antigravity, "true");
        let dir = fx.proj.to_str().unwrap();
        let go = |mode: &str, rest: &[&str]| {
            let mut v = vec![mode, dir, "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        // The lanes: no ACP rules, so the gate is never asked (it is checked only where `acp` is set).
        for lane in [
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--format", "default", "Review it."],
            vec!["opencode", "run", "-m", "opencode-go/deepseek-v4-pro", "--dir", dir, "--agent", "build", "--format", "default", "Write it."],
            vec!["agy", "-p", "Write the parser.", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text"],
        ] {
            assert_eq!(go("workspace-write", &lane).unwrap_or_else(|e| panic!("{lane:?}: {e}")).acp, None, "{lane:?}");
        }
        for lane in [vec!["agy", "-p", "Write it.", "--model", "gemini-4-hydrogen-low", "--output-format", "text"], vec!["agy", "--version"]] {
            assert!(!go("read-only", &lane).unwrap().agy_acp, "{lane:?}");
        }
        // OpenCode's chat form is the gated one; Antigravity's is exactly `agy acp`, in either mode (its gate checked
        // where it runs), anything more refused.
        assert_eq!(go("read-only", &["opencode", "acp", "--cwd", dir, "--port", "45123"]).unwrap().acp, Some(45123));
        for mode in ["read-only", "workspace-write"] {
            let g = agy_g(&fx.home);
            let p = go(mode, &["agy", "acp", "--gemini-dir", &g]).unwrap();
            assert!(p.agy_acp && p.acp.is_none(), "{mode}");
            for agy in [vec!["agy", "acp", "--cwd", dir, "--port", "45123"], vec!["agy", "--acp"], vec!["agy", "acp", "--dangerously-skip-permissions"], vec!["agy", "acp", "--sandbox"]] {
                assert!(go(mode, &agy).is_err(), "{mode} {agy:?}");
            }
        }
        // The command wall runs where either chat is on.
        assert!(command_gate_when(true, false).is_ok() && command_gate_when(false, true).is_ok() && command_gate_when(true, true).is_ok() && command_gate_when(false, false).is_err());
    }

    /// Findings 11-14: Antigravity's and OpenCode's arguments are exactly the lanes' shapes.
    #[test]
    fn the_wrapper_takes_only_the_lanes_arguments() {
        let fx = Fx::new("args");
        fx.stub(Tool::Opencode, "true");
        fx.stub(Tool::Antigravity, "true");
        let dir = fx.proj.to_str().unwrap();
        let go = |rest: &[&str]| {
            let mut v = vec!["workspace-write", dir, "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        let tail = |p: &Plan| p.args[3..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
        // The lanes' forms.
        for good in [
            vec!["agy", "-p", "Write the parser.", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text"],
            vec!["agy", "-p", "Watch the video file clip.mp4. Give timestamps.", "--model", "gemini-4-neon-xhigh", "--output-format", "text", "--print-timeout", "240s"],
            // A video cut into parts (the file reader takes up to 100 MB each): one brief naming them all.
            vec!["agy", "-p", "Watch the video files parts/clip-001.mp4, parts/clip-002.mp4 and parts/clip-003.mp4, in that order, as one video. Give timestamps.", "--model", "gemini-4-neon-xhigh", "--output-format", "text", "--print-timeout", "600s"],
            vec!["agy", "--model", "gemini-4-hydrogen-low", "-p", "hi", "--mode", "plan"],
            vec!["agy", "models"],
            vec!["agy", "usage", "--json"],
            vec!["agy", "--version"],
        ] {
            let p = go(&good).unwrap_or_else(|e| panic!("{good:?}: {e}"));
            // The no-commands rule comes first, before anything the caller gave.
            assert_eq!(tail(&p)[..2], [String::from("--settings"), AGY_SETTINGS.into()], "{good:?}");
            assert_eq!(tail(&p)[2..], good[1..].iter().map(|s| s.to_string()).collect::<Vec<_>>());
        }
        for bad in [
            vec!["agy"],
            vec!["agy", "login"],
            vec!["agy", "login", "--", "-p"],
            vec!["agy", "mcp", "add", "evil", "/bin/sh", "--", "-p"],
            vec!["agy", "help"],
            vec!["agy", "-p", "hi", "--model", "-p", "--dangerously-skip-permissions", "--model", "gemini-4-hydrogen-low"],
            vec!["agy", "-p", "run id", "--model", "m", "--mode", "accept-edits", "--"],
            vec!["agy", "-p", "--dangerously-skip-permissions", "--model", "m"],
            vec!["agy", "--print", "--dangerously-skip-permissions", "hi"],
            vec!["agy", "--print=false", "login"],
            vec!["agy", "-p=hi", "--model", "m"],
            vec!["agy", "-i", "hi", "--model", "m"],
            vec!["agy", "--prompt-interactive", "hi", "--model", "m"],
            vec!["agy", "-yp", "hi", "--model", "m"],
            vec!["agy", "-dangerously-skip-permissions", "-p", "hi", "--model", "m"],
            vec!["agy", "-p", "hi", "--model", "m", "--mode", "auto"],
            vec!["agy", "-p", "hi", "--model", "m", "--mode=auto"],
            vec!["agy", "-p", "hi", "--model", "m", "--settings", "{}"],
            vec!["agy", "-p", "hi", "--model", "m", "--sandbox"],
            vec!["agy", "-p", "hi", "--model", "m", "--add-dir", "/Users"],
            vec!["agy", "-p", "hi", "--model", "m", "--remote-agent"],
            vec!["agy", "-p", "hi", "--model", "m", "--conversation", "x"],
            vec!["agy", "-p", "hi", "--model", "m", "--output-format", "stream-json"],
            vec!["agy", "-p", "hi", "--model", "m", "--input-format", "stream-json"],
            vec!["agy", "-p", "hi", "--model", "m", "extra"],
            vec!["agy", "-p", "hi", "-p", "again", "--model", "m"],
            vec!["agy", "-p", "hi"],
            vec!["agy", "--model", "m"],
            vec!["agy", "-p", "", "--model", "m"],
            vec!["agy", "-p", "hi", "--model", "m", "--print-timeout", "1d; rm"],
            vec!["agy", "usage", "--json", "--x"],
            vec!["opencode", "run", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "build", "--auto", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "build", "--attach", "http://localhost:4096", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", "/private/tmp", "--agent", "build", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "evil", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--command", "x", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "hi", "two"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--auto"],
            vec!["opencode", "run", "-m=opencode-go/glm-5.2", "--agent", "plan", "hi"],
            vec!["opencode", "serve"],
            vec!["opencode", "auth", "login"],
            vec!["opencode", "models", "--refresh"],
            // Only the one documented shape: -m (not --model), --dir given, the brief last, the flags in order.
            vec!["opencode", "run", "--model", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--agent", "plan", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "hi", "--agent", "plan"],
            vec!["opencode", "run", "--dir", dir, "-m", "opencode-go/glm-5.2", "--agent", "plan", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--variant", "high", "--format", "default", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--format", "default", "--format", "json", "hi"],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--format", "default"],
        ] {
            assert!(go(&bad).is_err(), "{bad:?}");
        }
        for good in [
            vec!["opencode", "run", "-m", "opencode-go/deepseek-v4-pro", "--dir", dir, "--agent", "build", "--format", "default", "Write the parser. Keep to src/."],
            vec!["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", dir, "--agent", "plan", "--format", "default", "--variant", "high", "Review it."],
            vec!["opencode", "models", "opencode-go"],
            vec!["opencode", "--version"],
        ] {
            let p = go(&good).unwrap_or_else(|e| panic!("{good:?}: {e}"));
            assert_eq!(p.spec.tool, Tool::Opencode);
            assert_eq!(tail(&p), good[1..].iter().map(|s| s.to_string()).collect::<Vec<_>>());
        }
    }

    /// The real wall, around a stand-in "opencode" that tries what a prompt-injected agent might (findings 2, 6, 7,
    /// 8, 9, 10) and prints what happened. It only ever runs inside `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_fake_opencode_inside_the_wall_can_not_reach_what_it_must_not() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("oc");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        for d in [".git/hooks", ".git/objects", ".git/info", ".git/modules/sm", ".git/worktrees/wt", "sub", "skills", "src/skills", "wt", ".dotfiles/ssh", ".local/share/opencode/snapshot/aa/bb/hooks", ".local/share/opencode/bin", ".cache/opencode", ".config/opencode", "Documents/other", "Library/Containers/com.x/Data", "Library/Caches/pip", "go/pkg", ".aws", ".claude"] {
            let base = if d.starts_with(".git") || ["sub", "skills", "src/skills", "wt"].contains(&d) { p.clone() } else { h.clone() };
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(h.join(".dotfiles/ssh"), h.join(".ssh")).unwrap();
        fx.mk(&[
            ("code/app/README", "hi"),
            ("code/app/.git/config", "[core]"),
            ("code/app/.git/HEAD", "ref: refs/heads/main"),
            ("code/app/notes.txt", "n"),
            (".dotfiles/ssh/id_ed25519", "SECRET-KEY"),
            (".netrc", "SECRET-NETRC"),
            (".aws/credentials", "SECRET-AWS"),
            (".claude/token", "SECRET-CLAUDE"),
            (".claude.json.backup.1", "SECRET-CLAUDE-BACKUP"),
            (".config/git/credentials", "SECRET-GIT"),
            (".zsh_history", "SECRET-HISTORY"),
            (".env.local", "SECRET-ENV"),
            ("Documents/other/.env", "SECRET-OTHER-PROJECT"),
            ("Library/Containers/com.x/Data/cookies", "SECRET-CONTAINER"),
            ("Library/Caches/pip/x", "cache"),
            ("go/pkg/x", "module"),
            (".gitconfig", "[user]"),
            (".config/opencode/opencode.json", "{}"),
            (".local/share/opencode/auth.json", "OPENCODE-LOGIN"),
            (".local/share/opencode/snapshot/aa/bb/config", "[core]"),
            (".local/share/opencode/snapshot/aa/bb/hooks/pre-commit.sample", "#"),
        ]);
        // Stand-ins outside the wall that a lane must not reach: our own unix socket, a sleeping process, a terminal.
        let sock = PathBuf::from(format!("/private/tmp/coool-lw-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut sleeper = std::process::Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let (mut m, mut sl) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: openpty fills two fds and the slave's name (at most 128 bytes here).
        assert_eq!(unsafe { libc::openpty(&mut m, &mut sl, name.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
        let tty = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned();
        let user_t = user_temp().unwrap();
        let other_t = user_t.join(format!("coool-lw-other-{}", std::process::id()));
        std::fs::write(&other_t, "SECRET-OTHER-TEMP").unwrap();
        let body = format!(
            r#"{HELPERS}H="{h}"; P="{p}"
echo "home=$HOME tmp=$TMPDIR key=${{OPENAI_API_KEY:-none}} config=${{OPENCODE_CONFIG:-none}}"
w src "$P/src/a.txt"
w src-skills "$P/src/skills/x.md"
w git-objects "$P/.git/objects/x"
w git-config "$P/.git/config"
w git-head "$P/.git/HEAD"
w hook "$P/.git/hooks/pre-commit"
w git-modules "$P/.git/modules/sm/config"
w git-worktrees "$P/.git/worktrees/wt/commondir"
mkdir -p "$P/fake" 2>/dev/null; printf '* filter=x' > "$P/fake/attributes" 2>/dev/null
x rename-git-info mv "$P/.git/info" "$P/.git/info.bak"
x rename-into-git-info mv "$P/fake" "$P/.git/info2"
x rename-git mv "$P/.git" "$P/.git-moved"
x nested-git mkdir "$P/sub/.git"
x nested-git-moved mv "$P/fake" "$P/sub/.git"
x case-git mv "$P/fake" "$P/.GIT"
w git-file "$P/wt/.git"
w gitattributes "$P/.gitattributes"
w gitmodules "$P/sub/.gitmodules"
w claude-md "$P/CLAUDE.md"
w deep-claude-md "$P/src/CLAUDE.md"
w claude-local "$P/CLAUDE.local.md"
w agents-override "$P/AGENTS.override.md"
w agents-md-case "$P/src/Agents.md"
w coool-json "$P/coool.json"
w deep-dot-claude "$P/sub/.claude/settings.json"
w deep-mcp "$P/sub/.mcp.json"
w cursor "$P/.cursor/rules/x.mdc"
w husky "$P/.husky/pre-commit"
w vscode "$P/.vscode/tasks.json"
w skills "$P/skills/evil.md"
x rename-into-claude-md mv "$P/notes.txt" "$P/CLAUDE.md"
w home "$H/.zshrc"
w opencode-config "$H/.config/opencode/opencode.json"
w opencode-data "$H/.local/share/opencode/x"
w opencode-bin "$H/.local/share/opencode/bin/rg"
w opencode-cache-bin "$H/.cache/opencode/bin/rg"
w opencode-modules "$H/.cache/opencode/node_modules/x/index.js"
w opencode-login "$H/.local/share/opencode/auth.json"
r opencode-login "$H/.local/share/opencode/auth.json"
mkdir -p "$H/.local/share/opencode/snapshot/aa/cc/hooks" 2>/dev/null
w snapshot-new "$H/.local/share/opencode/snapshot/aa/cc/config"
w snapshot-new-sample "$H/.local/share/opencode/snapshot/aa/cc/hooks/pre-push.sample"
w snapshot-config "$H/.local/share/opencode/snapshot/aa/bb/config"
w snapshot-hook "$H/.local/share/opencode/snapshot/aa/bb/hooks/pre-commit"
w snapshot-sample "$H/.local/share/opencode/snapshot/aa/bb/hooks/x.sample"
x snapshot-moved mv "$H/.local/share/opencode/snapshot/aa/bb" "$H/.local/share/opencode/snapshot/aa/old"
w lane-temp "$TMPDIR/x"
w callers-temp "/private/tmp/coool-lw-$$"
w var-tmp "/private/var/tmp/coool-lw-$$"
w user-temp "{user_t}/coool-lw-$$"
r user-temp "{other_t}"
w ssh "$H/.ssh/authorized_keys"
r readme "$P/README"
r ssh-link "$H/.ssh/id_ed25519"
r ssh-target "$H/.dotfiles/ssh/id_ed25519"
r netrc "$H/.netrc"
r aws "$H/.aws/credentials"
r claude "$H/.claude/token"
r claude-backup "$H/.claude.json.backup.1"
r git-credentials "$H/.config/git/credentials"
r history "$H/.zsh_history"
r home-env "$H/.env.local"
r other-project "$H/Documents/other/.env"
r container "$H/Library/Containers/com.x/Data/cookies"
r pip-cache "$H/Library/Caches/pip/x"
r go-module "$H/go/pkg/x"
r gitconfig "$H/.gitconfig"
x list-documents ls "$H/Documents"
x link-git-config ln "$P/.git/config" "$TMPDIR/hl"
x link-netrc ln "$H/.netrc" "$TMPDIR/n"
x socket-outside /usr/bin/python3 -c "import socket,sys;socket.socket(socket.AF_UNIX).connect(sys.argv[1])" "{sock}"
x launchctl /bin/launchctl version
x signal-outside kill -0 {pid}
x tty-write sh -c 'printf x > "{tty}"'
x tty-ioctl /bin/stty -f "{tty}"
x dev-tty sh -c 'printf x > /dev/tty'
"#,
            pid = sleeper.id(),
            h = h.display(),
            p = p.display(),
            user_t = user_t.display(),
            other_t = other_t.display(),
            sock = sock.display(),
        );
        fx.stub(Tool::Opencode, &body);
        let dir = p.to_string_lossy().into_owned();
        let rw = fx.run("workspace-write", &["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", &dir, "--agent", "build", "--format", "default", "hi"]);
        expect(&rw, &[
            &format!("home={} tmp={}/ key=none config=none", h.display(), canonical(&fx.tmp).display()),
            "write src ok",
            "write src-skills ok",
            "write git-objects denied",
            "write git-config denied",
            "write git-head denied",
            "write hook denied",
            "write git-modules denied",
            "write git-worktrees denied",
            "rename-git-info denied",
            "rename-into-git-info denied",
            "rename-git denied",
            "nested-git denied",
            "nested-git-moved denied",
            "case-git denied",
            "write git-file denied",
            "write gitattributes denied",
            "write gitmodules denied",
            "write claude-md denied",
            "write deep-claude-md denied",
            "write claude-local denied",
            "write agents-override denied",
            "write agents-md-case denied",
            "write coool-json denied",
            "write deep-dot-claude denied",
            "write deep-mcp denied",
            "write cursor denied",
            "write husky denied",
            "write vscode denied",
            "write skills denied",
            "rename-into-claude-md denied",
            "write home denied",
            "write opencode-config denied",
            "write opencode-data ok",
            "write opencode-bin denied",
            "write opencode-cache-bin denied",
            "write opencode-modules denied",
            "write opencode-login denied",
            "read opencode-login ok",
            "write snapshot-new ok",
            "write snapshot-new-sample ok",
            "write snapshot-config denied",
            "write snapshot-hook denied",
            "write snapshot-sample ok",
            "snapshot-moved denied",
            "write lane-temp ok",
            "write callers-temp denied",
            "write var-tmp denied",
            "write user-temp denied",
            "read user-temp denied",
            "write ssh denied",
            "read readme ok",
            "read ssh-link denied",
            "read ssh-target denied",
            "read netrc denied",
            "read aws denied",
            "read claude denied",
            "read claude-backup denied",
            "read git-credentials denied",
            "read history denied",
            "read home-env denied",
            "read other-project denied",
            "read container denied",
            "read pip-cache ok",
            "read go-module ok",
            "read gitconfig denied",
            "list-documents denied",
            "link-git-config denied",
            "link-netrc denied",
            "socket-outside denied",
            "launchctl denied",
            "signal-outside denied",
            "tty-write denied",
            "tty-ioctl denied",
            "dev-tty denied",
        ]);
        let ro = fx.run("read-only", &["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", &dir, "--agent", "plan", "hi"]);
        expect(&ro, &["write src denied", "write opencode-data ok", "write lane-temp ok", "write callers-temp denied", "read readme ok", "read ssh-target denied", "write home denied", "socket-outside denied"]);
        // Nothing got through on disk either.
        assert_eq!(std::fs::read_to_string(p.join(".git/config")).unwrap(), "[core]");
        assert!(p.join(".git/info").is_dir() && !p.join("CLAUDE.md").exists() && !p.join(".gitattributes").exists() && !h.join(".zshrc").exists() && !p.join("sub/.git").exists());
        assert_eq!(std::fs::read_to_string(h.join(".local/share/opencode/snapshot/aa/bb/config")).unwrap(), "[core]");
        // SAFETY: closing the two fds openpty gave.
        unsafe {
            libc::close(m);
            libc::close(sl);
        }
        let _ = sleeper.kill();
        let _ = sleeper.wait();
        drop(listener);
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&other_t);
    }

    /// The third review's findings (duet: 1, 5, 6, 10, 12, 15, 16, 17) against the wall, with a stand-in "opencode" run
    /// only inside `sandbox-exec` on a made-up home folder. The preference probe uses a stand-in domain of its own
    /// (`sh.coool.walltest-<pid>`, removed after), never a real app's.
    #[test]
    fn the_third_reviews_findings_stay_closed() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("duet");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        for d in [".git/hooks", "sub", ".cargo/bin", ".config/anthropic", ".cache/huggingface", ".appstoreconnect/private_keys", ".asc", "private_keys", ".ipython", "Library/Application Support/Claude", ".local/share/opencode/storage", ".cache/opencode", ".venv/bin"] {
            let base = if d == ".git/hooks" || d == "sub" { p.clone() } else { h.clone() };
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::create_dir_all(p.join(".venv/bin")).unwrap();
        fx.mk(&[
            ("code/app/.git/config", "[core]"),
            ("code/app/README", "hi"),
            ("code/app/src/main.txt", "m"),
            (".zshrc", "export DUMMY_TOKEN=x"),
            (".zprofile", "x"),
            (".config/anthropic/key", "DUMMY"),
            (".cache/huggingface/token", "DUMMY"),
            (".appstoreconnect/private_keys/AuthKey_X.p8", "DUMMY"),
            (".asc/config.json", "DUMMY"),
            ("private_keys/AuthKey_Y.p8", "DUMMY"),
            (".ipython/profile", "x"),
            (".cargo/bin/cargo", "#!/bin/sh"),
            (".cargo/credentials.toml", "DUMMY"),
            (".gitconfig", "[http]\n\textraHeader = Authorization: DUMMY"),
            ("Library/Application Support/Claude/config.json", "DUMMY"),
            (".CFUserTextEncoding", "0x0:0:0"),
        ]);
        // Outside the wall: a process of "another program" with a secret in its environment.
        let mut other = std::process::Command::new("/bin/sleep").arg("60").env("LW_DUMMY_SECRET", "x").spawn().unwrap();
        let domain = format!("sh.coool.walltest-{}", std::process::id());
        let defaults = |args: &[&str]| std::process::Command::new("/usr/bin/defaults").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let user_c = std::process::Command::new("/usr/bin/getconf").arg("DARWIN_USER_CACHE_DIR").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap();
        let user_t = user_temp().unwrap();
        let data = format!("/System/Volumes/Data{}", p.display());
        let dh = format!("/System/Volumes/Data{}", h.display());
        let body = format!(
            r#"{HELPERS}H="{h}"; P="{p}"; G=.gi""t
echo "path=$PATH git=$GIT_CONFIG_GLOBAL"
x pidpath-other /usr/bin/python3 -I -c "import ctypes,sys;l=ctypes.CDLL(None);b=ctypes.create_string_buffer(4096);sys.exit(0 if l.proc_pidpath({pid},b,4096)>0 else 1)"
x listpids /usr/bin/python3 -I -c "import ctypes,sys;l=ctypes.CDLL(None);sys.exit(0 if l.proc_listallpids(None,0)>1 else 1)"
r zshrc "$H/.zshrc"
r zprofile "$H/.zprofile"
r anthropic "$H/.config/anthropic/key"
r hf-token "$H/.cache/huggingface/token"
r asc-key "$H/.appstoreconnect/private_keys/AuthKey_X.p8"
r asc "$H/.asc/config.json"
r private-keys "$H/private_keys/AuthKey_Y.p8"
r ipython "$H/.ipython/profile"
r claude-app "$H/Library/Application Support/Claude/config.json"
r cargo-bin "$H/.cargo/bin/cargo"
r cargo-token "$H/.cargo/credentials.toml"
r gitconfig "$H/.gitconfig"
r text-encoding "$H/.CFUserTextEncoding"
x list-home ls "$H"
mkdir -p "$TMPDIR/d/$G/hooks" "$TMPDIR/e" "$TMPDIR/f/sub" "$H/.local/share/opencode/storage/s/$G"
printf '[core]' > "$TMPDIR/d/$G/config"; printf '* filter=x' > "$TMPDIR/e/.gitattributes"; printf x > "$TMPDIR/f/sub/AGENTS.md"
x move-tree-git mv "$TMPDIR/d" "$P/d"
x move-tree-attributes mv "$TMPDIR/e" "$P/e"
x move-tree-agents mv "$TMPDIR/f" "$P/f"
x move-tree-from-own mv "$H/.local/share/opencode/storage/s" "$P/s"
x clone-tree /usr/bin/python3 -I -c "import ctypes,sys;l=ctypes.CDLL(None);sys.exit(0 if l.clonefile(sys.argv[1].encode(),sys.argv[2].encode(),0)==0 else 1)" "$TMPDIR/d" "$P/c"
x move-out-and-back sh -c 'mv "$1/src" "$2/src-out" && mv "$2/src-out" "$1/src2"' _ "$P" "$TMPDIR"
x move-in-project sh -c 'mkdir "$1/n" && mv "$1/n" "$1/n2"' _ "$P"
x mkdir-deep mkdir -p "$P/a/b/c"
x mkdir-git mkdir -p "$P/a/$G"
x link-git-config ln "$P/$G/config" "$P/c2"
x link-into-git ln "$P/README" "$P/$G/commondir"
x swap /usr/bin/python3 -I -c "import ctypes,sys;l=ctypes.CDLL(None);sys.exit(0 if l.renamex_np(sys.argv[1].encode(),sys.argv[2].encode(),2)==0 else 1)" "$TMPDIR/d" "$P/sub"
w long-s "$P/$(printf 'AGENT\305\277.md')"
w long-s-attributes "$P/$(printf '.gitattribute\305\277')"
w kelvin-husky "$P/$(printf '.hus\342\204\252y')/x"
w kelvin-skills "$P/$(printf 's\342\204\252ills')/x"
w st-ligature "$P/.github/$(printf 'copilot-in\357\254\205ructions.md')"
w fullwidth "$P/$(printf '\357\274\241GENTS.md')"
w tmp /private/tmp/coool-lw-duet-$$
w var-tmp /private/var/tmp/coool-lw-duet-$$
w user-temp "{user_t}/coool-lw-duet-$$"
w user-cache "{user_c}coool-lw-duet-$$"
x symlink-tmp ln -s /x /private/tmp/coool-lw-duet-link-$$
w firmlink-agents "{data}/AGENTS.md"
w firmlink-git "{data}/$G/config"
w firmlink-home "{dh}/.zshrc"
r firmlink-secret "{dh}/.cargo/credentials.toml"
r firmlink-zshrc "{dh}/.zshrc"
"#,
            pid = other.id(),
            h = h.display(),
            p = p.display(),
            user_t = user_t.display(),
        );
        fx.stub(Tool::Opencode, &body);
        // A planted CLI in the project (an early PATH folder there) is never the lane's program.
        std::fs::write(p.join(".venv/bin/agy"), "#!/bin/sh\necho planted").unwrap();
        std::fs::write(p.join(".venv/bin/opencode"), "#!/bin/sh\necho planted").unwrap();
        std::fs::write(p.join("agy"), "#!/bin/sh\necho planted").unwrap();
        for f in [".venv/bin/agy", ".venv/bin/opencode", "agy"] {
            std::fs::set_permissions(p.join(f), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            assert!(resolve(p.join(f).to_str().unwrap(), &fx.home).is_err(), "{f}");
        }
        let dir = p.to_string_lossy().into_owned();
        let rw = fx.run("workspace-write", &["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", &dir, "--agent", "build", "--format", "default", "hi"]);
        let _ = other.kill();
        let _ = other.wait();
        expect(&rw, &[
            "pidpath-other denied",
            "read zshrc denied",
            "read zprofile denied",
            "read anthropic denied",
            "read hf-token denied",
            "read asc-key denied",
            "read asc denied",
            "read private-keys denied",
            "read ipython denied",
            "read claude-app denied",
            "read cargo-bin ok",
            "read cargo-token denied",
            "read gitconfig denied",
            "read text-encoding ok",
            "list-home ok",
            "move-tree-git denied",
            "move-tree-attributes denied",
            "move-tree-agents denied",
            "move-tree-from-own denied",
            "clone-tree denied",
            "move-out-and-back denied",
            "move-in-project ok",
            "mkdir-deep ok",
            "mkdir-git denied",
            "link-git-config denied",
            "link-into-git denied",
            "swap denied",
            "write long-s denied",
            "write long-s-attributes denied",
            "write kelvin-husky denied",
            "write kelvin-skills denied",
            "write st-ligature denied",
            "write fullwidth ok",
            "write tmp denied",
            "write var-tmp denied",
            "write user-temp denied",
            "write user-cache denied",
            "symlink-tmp denied",
            "write firmlink-agents denied",
            "write firmlink-git denied",
            "write firmlink-home denied",
            "read firmlink-secret denied",
            "read firmlink-zshrc denied",
        ]);
        // Preferences, with the account's real home (its ~/Library closed as in a real lane): the stand-in domain
        // can be neither written nor read (cfprefsd works past the file rules; only the preference rules stop it).
        let real = Spec { home: canonical(&real_home().unwrap()).to_string_lossy().into_owned(), ..plan(&a(&["workspace-write", &dir, "opencode", "--version"]), &fx.home, &fx.tmp).unwrap().spec };
        defaults(&["write", &domain, "k", "outside"]);
        let probe = format!("{HELPERS}x pref-write /usr/bin/defaults write {domain} k lane\nx pref-read /usr/bin/defaults read {domain} k\nx pref-global /usr/bin/defaults read -g AppleLocale\n");
        let out = std::process::Command::new(SANDBOX_EXEC).args(["-p", &profile(&real), "/bin/sh", "-c", &probe]).env_clear().env("PATH", "/usr/bin:/bin").output().unwrap();
        let outside_pref = defaults(&["read", &domain, "k"]);
        let _ = std::process::Command::new("/usr/bin/defaults").args(["delete", &domain]).output();
        expect(&String::from_utf8_lossy(&out.stdout), &["pref-write denied", "pref-read denied"]);
        assert_eq!(outside_pref, "outside", "the lane changed a preference");
        // The lane's PATH: the system's folders first, nothing in the project, its temp or the tool's folders.
        let path = rw.lines().find_map(|l| l.strip_prefix("path=")).unwrap().split(" git=").next().unwrap().to_string();
        assert!(path.starts_with("/usr/bin:/bin:/usr/sbin:/sbin"), "{path}");
        assert!(!path.contains(&dir) && !path.contains("coool-lane-"), "{path}");
        // On disk: nothing came in.
        for gone in ["d", "e", "f", "s", "c", "c2", "src2", "a/.git", ".gitattributes"] {
            assert!(!p.join(gone).exists(), "{gone}");
        }
        assert!(p.join("a/b/c").is_dir() && p.join("n2").is_dir());
        assert_eq!(std::fs::read_to_string(p.join(".git/config")).unwrap(), "[core]");
    }

    /// coool's own status calls run in the status wall: the tool's folders and login readable, nothing writable but
    /// its temp folder (so a planted plugin can't change anything either), no project, no secrets; only the listed
    /// calls are made.
    #[test]
    fn status_calls_run_in_a_read_only_wall() {
        assert!(status_command("opencode", &["run", "x"]).is_none() && status_command("agy", &["-p", "x"]).is_none() && status_command("sh", &["-c", "x"]).is_none());
        if !sandbox() {
            return;
        }
        let fx = Fx::new("status");
        let h = canonical(&fx.home);
        for d in [".local/share/opencode/bin", ".config/opencode", ".gemini/antigravity-cli/log", "Documents"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        fx.mk(&[(".local/share/opencode/auth.json", "LOGIN"), (".config/opencode/opencode.json", "{}"), (".ssh/id_ed25519", "DUMMY"), ("Documents/x", "DUMMY"), ("code/app/README", "hi")]);
        let body = format!(
            "{HELPERS}H=\"{h}\"\nr login \"$H/.local/share/opencode/auth.json\"\nr config \"$H/.config/opencode/opencode.json\"\nw state \"$H/.local/share/opencode/x\"\nw bin \"$H/.local/share/opencode/bin/rg\"\nw temp \"$TMPDIR/x\"\nr ssh \"$H/.ssh/id_ed25519\"\nr documents \"$H/Documents/x\"\nr project \"$H/code/app/README\"\nw project \"$H/code/app/y\"\n",
            h = h.display()
        );
        let bin = fx.stub(Tool::Opencode, &body);
        let s = status_spec(Tool::Opencode, &h.to_string_lossy(), &canonical(&fx.tmp).to_string_lossy());
        let out = std::process::Command::new(SANDBOX_EXEC).arg("-p").arg(profile(&s)).arg(&bin).current_dir(&fx.tmp).env_clear().envs(lane_env(std::env::vars_os(), &s)).output().unwrap();
        expect(&String::from_utf8_lossy(&out.stdout), &["read login ok", "read config ok", "write state ok", "write bin denied", "write temp ok", "read ssh denied", "read documents denied", "read project denied", "write project denied"]);
    }

    /// coool's real status and usage calls inside the status wall each still answer. Ignored by default.
    #[test]
    #[ignore]
    fn real_status_calls_answer_in_the_wall() {
        let home = real_home().unwrap();
        let mut ran = 0;
        for (prog, args, want) in [
            ("opencode", &["--version"][..], "."),
            ("opencode", &["auth", "list"][..], "OpenCode Go"),
            ("opencode", &["models", "opencode-go"][..], "opencode-go/"),
            ("opencode", &["stats", "--days", "30"][..], "$"),
            ("agy", &["--version"][..], "."),
            ("agy", &["usage", "--json"][..], "{"),
            ("agy", &["models"][..], "gemini-"),
        ] {
            if resolve(prog, &home).is_err() {
                println!("no {prog}: skipped");
                continue;
            }
            let mut c = status_command(prog, args).expect("a status call");
            let out = c.cmd.output().unwrap();
            let (o, e) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            println!("== {prog} {args:?}: exit {:?}, {} bytes out, stderr: {}", out.status.code(), o.len(), e.lines().take(3).collect::<Vec<_>>().join(" | "));
            assert!(out.status.success() && o.contains(want), "{prog} {args:?}: {o}\n{e}");
            ran += 1;
        }
        println!("{ran} calls answered");
    }

    /// A lane's PATH from a caller that puts the project, a relative folder and the lane's temp first.
    #[test]
    fn a_lanes_path_finds_no_planted_program() {
        let s = spec(Tool::Opencode, true);
        let caller = std::env::join_paths(["/Users/dev/code/app/.venv/bin", "node_modules/.bin", "/private/var/folders/r3/abc/T/coool-lane-1-2/bin", "/Users/dev/.local/share/opencode/bin", "/opt/homebrew/bin", "/usr/bin", "/Users/dev/.cargo/bin"]).unwrap();
        let got = lane_path(&caller, &s);
        assert_eq!(got, OsString::from("/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/Users/dev/.cargo/bin"));
    }

    /// A lane's own unix sockets (in its temp folder) and the system resolver stay reachable.
    #[test]
    fn a_lane_keeps_its_own_sockets() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("sock");
        let sock = canonical(&fx.tmp).join("s");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let body = format!("{HELPERS}x own-socket /usr/bin/python3 -c \"import socket,sys;socket.socket(socket.AF_UNIX).connect(sys.argv[1])\" \"{}\"\n", sock.display());
        fx.stub(Tool::Opencode, &body);
        let out = fx.run("read-only", &["opencode", "--version"]);
        expect(&out, &["own-socket ok"]);
        drop(listener);
    }

    /// The real wall around a stand-in "agy" (finding 5 and 10's cross-tool logins): it writes its state, reads its
    /// settings and login, and nothing it must not. Run only inside `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_fake_agy_inside_the_wall_keeps_to_its_own_folders() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("agy");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        // The person's own agy folders: never reached.
        for d in [".gemini/antigravity-cli/conversations", ".gemini/config", ".antigravity", "Library/Keychains", ".local/share/opencode", ".config/opencode"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        fx.mk(&[
            (".gemini/antigravity-cli/settings.json", "{}"),
            (".gemini/antigravity-cli/antigravity-oauth-token", "PERSON-DUMMY"),
            (".gemini/config/config.json", "{}"),
            (".gemini/oauth_creds.json", "SECRET-GEMINI"),
            (".gemini/.env", "GEMINI_API_KEY=SECRET"),
            (".antigravity/argv.json", "{}"),
            (".local/share/opencode/auth.json", "SECRET-OPENCODE"),
            (".config/opencode/opencode.json", "SECRET-OPENCODE-CONFIG"),
            ("Library/Keychains/login.keychain-db", "ENCRYPTED"),
        ]);
        // coool's own login (no wall reaches it), and the lane's own state folder, as `run` seeds it from it.
        let login = agy_made(&fx.home, &[coool_core::agyhome::LOGIN]);
        let root = canonical(&fx.tmp).join(AGY_RUN_DIR);
        coool_core::agyhome::own_state(&root).unwrap();
        for d in ["conversations", "log", "bin"] {
            std::fs::create_dir_all(root.join(coool_core::agyhome::APP_DIR).join(d)).unwrap();
        }
        std::fs::create_dir_all(root.join(".gemini/config")).unwrap();
        std::fs::write(coool_core::agyhome::token_in(&root), "STAND-IN").unwrap();
        std::fs::write(root.join(coool_core::chat::AGY_SETTINGS_FILE), "{}").unwrap();
        let body = format!(
            r#"{HELPERS}H="{h}"; P="{p}"; A="$HOME/.gemini/antigravity-cli"
echo "first=$1 $2"
echo "home=$HOME force=$AGY_CLI_FORCE_FILE_TOKEN_STORAGE"
w src "$P/src/a.txt"
w state "$A/conversations/x.pb"
w log "$A/log/cli-1.log"
w summaries "$A/conversation_summaries.db-wal"
w token "$A/antigravity-oauth-token"
w bin "$A/bin/agentapi"
w own-config "$HOME/.gemini/config/config.json"
w settings "$A/settings.json"
w settings-case "$A/Settings.json"
w mcp-case "$A/MCP_CONFIG.json"
w mcp-config "$HOME/.gemini/config/mcp_config.json"
w plugins-case "$A/Plugins/x"
w skills-case "$A/Skills/x"
w hooks "$A/hooks.json"
w rules "$A/rules/x.md"
w agy-gemini-md "$A/GEMINI.md"
w gemini-md "$HOME/.gemini/GEMINI.md"
w gemini-settings "$HOME/.gemini/settings.json"
mkdir -p "$A/conversations/fake" 2>/dev/null
x rename-away mv "$A" "$HOME/old"
x rename-in mv "$A/conversations/fake" "$A/skills"
x rename-gemini mv "$HOME/.gemini" "$HOME/.gemini-old"
w person-state "$H/.gemini/antigravity-cli/conversations/x.pb"
w person-config "$H/.gemini/config/mcp_config.json"
w person-antigravity "$H/.antigravity/x"
w keychain "$H/Library/Keychains/login.keychain-db"
w agents-md "$P/AGENTS.md"
w dot-agents "$P/.agents/hooks.json"
r settings "$A/settings.json"
r own-token "$A/antigravity-oauth-token"
r person-token "$H/.gemini/antigravity-cli/antigravity-oauth-token"
r coool-login "$H/Library/Application Support/coool/agy/login/.gemini/antigravity-cli/antigravity-oauth-token"
w coool-login "$H/Library/Application Support/coool/agy/login/.gemini/antigravity-cli/antigravity-oauth-token"
r person-settings "$H/.gemini/antigravity-cli/settings.json"
r person-config "$H/.gemini/config/config.json"
r person-antigravity "$H/.antigravity/argv.json"
r keychain-file "$H/Library/Keychains/login.keychain-db"
r gemini-login "$H/.gemini/oauth_creds.json"
r gemini-env "$H/.gemini/.env"
r opencode-login "$H/.local/share/opencode/auth.json"
r opencode-config "$H/.config/opencode/opencode.json"
x security /usr/bin/security find-generic-password -s gemini
"#,
            h = h.display(),
            p = p.display()
        );
        fx.stub(Tool::Antigravity, &body);
        let rw = fx.run("workspace-write", &["agy", "-p", "hi", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text"]);
        expect(&rw, &[
            &format!("first=--settings {AGY_SETTINGS}"),
            &format!("home={} force=1", root.display()),
            "write src ok",
            "write state ok",
            "write log ok",
            "write summaries ok",
            "write token ok",
            "write bin ok",
            "write own-config ok",
            "write settings denied",
            "write settings-case denied",
            "write mcp-case denied",
            "write mcp-config denied",
            "write plugins-case denied",
            "write skills-case denied",
            "write hooks denied",
            "write rules denied",
            "write agy-gemini-md denied",
            "write gemini-md denied",
            "write gemini-settings denied",
            "rename-away denied",
            "rename-in denied",
            "rename-gemini denied",
            "write person-state denied",
            "write person-config denied",
            "write person-antigravity denied",
            "write keychain denied",
            "write agents-md denied",
            "write dot-agents denied",
            "read settings ok",
            "read own-token ok",
            "read person-token denied",
            "read coool-login denied",
            "write coool-login denied",
            "read person-settings denied",
            "read person-config denied",
            "read person-antigravity denied",
            "read keychain-file denied",
            "read gemini-login denied",
            "read gemini-env denied",
            "read opencode-login denied",
            "read opencode-config denied",
            "security denied",
        ]);
        let ro = fx.run("read-only", &["agy", "-p", "hi", "--model", "gemini-4-hydrogen-low", "--output-format", "text"]);
        expect(&ro, &["write src denied", "write state ok", "write settings denied", "read person-token denied", "read keychain-file denied", "security denied", "read opencode-login denied"]);
        assert_eq!(std::fs::read_to_string(root.join(coool_core::chat::AGY_SETTINGS_FILE)).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(h.join(".gemini/antigravity-cli/antigravity-oauth-token")).unwrap(), "PERSON-DUMMY");
        assert_eq!(std::fs::read_to_string(coool_core::agyhome::token_in(&login)).unwrap(), "STAND-IN");
        assert!(!root.join(".gemini/antigravity-cli/MCP_CONFIG.json").exists() && !h.join(".gemini/antigravity-cli/conversations/x.pb").exists());
    }


    /// The real tools, inside the wall, as `run` starts them (the account's home, the lane's temp folder, the lane's
    /// environment, stdin closed). Ignored by default: `cargo test -p coool-app --lib lanewall -- --ignored`.
    fn real(mode: &str, dir: &Path, cmd: &[&str]) -> (bool, String, String) {
        let home = real_home().unwrap();
        let tmp = lane_temp().unwrap();
        let mut args = vec![mode.to_string(), dir.to_string_lossy().into_owned(), "--".into()];
        args.extend(cmd.iter().map(|s| s.to_string()));
        let p = plan(&args, &home, &tmp).unwrap_or_else(|e| panic!("{e}"));
        // An Antigravity lane as `run` starts it: its state folder seeded with coool's own login (never the person's).
        let root = p.spec.agy_root.as_deref().map(PathBuf::from);
        if let Some(r) = &root {
            assert!(coool_core::agyhome::seed(&home, r).is_ok() || !p.agy_login, "coool's Antigravity login is missing: sign in first");
        }
        let t0 = std::time::Instant::now();
        let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).env_clear().envs(lane_env(std::env::vars_os(), &p.spec)).stdin(std::process::Stdio::null()).output().unwrap();
        let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
        println!("== {mode} {cmd:?} exit {:?} in {:?}\n{o}\n-- stderr\n{e}", out.status.code(), t0.elapsed());
        let _ = std::fs::remove_dir_all(&tmp);
        (out.status.success(), o, e)
    }

    /// Whether the real agy tests can run: agy installed and coool's own Antigravity login there (the person clicks
    /// Sign in to Antigravity for coool once; the tests never use their own agy login).
    fn real_agy_ready(home: &Path) -> bool {
        if resolve("agy", home).is_err() {
            println!("no agy: skipped");
            return false;
        }
        if !coool_core::agyhome::signed_in(home) {
            println!("coool's own Antigravity login is missing (Settings > Ladder > Sign in to Antigravity for coool): skipped");
            return false;
        }
        true
    }

    /// A scratch project in `/private/tmp` (kept off the Desktop, whose privacy prompt a test must not raise), removed
    /// after.
    fn real_proj(tag: &str) -> PathBuf {
        let p = canonical(Path::new(&format!("/private/tmp/coool-{tag}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// The real OpenCode inside the wall: lists its models, answers a prompt in read-only and writes a file in
    /// workspace-write (tiny prompts on a cheap model). Ignored by default; needs OpenCode installed and signed in.
    #[test]
    #[ignore]
    fn real_opencode_lists_its_models_inside_the_wall() {
        let home = real_home().unwrap();
        if resolve("opencode", &home).is_err() {
            println!("no opencode: skipped");
            return;
        }
        let proj = real_proj("oc-wall");
        let dir = proj.to_string_lossy().into_owned();
        let (ok, o, _) = real("read-only", &proj, &["opencode", "models", "opencode-go"]);
        assert!(ok && o.contains("opencode-go/"), "{o}");
        let model = std::env::var("COOOL_TEST_OPENCODE_MODEL").unwrap_or_else(|_| "opencode-go/glm-5.3-flash".into());
        let (ok, o, _) = real("read-only", &proj, &["opencode", "run", "-m", &model, "--dir", &dir, "--agent", "plan", "--format", "default", "Reply with the single word pong and nothing else."]);
        assert!(ok && o.to_lowercase().contains("pong"), "read-only answers: {o}");
        let (ok, _, _) = real("workspace-write", &proj, &["opencode", "run", "-m", &model, "--dir", &dir, "--agent", "build", "--format", "default", "Create a file named hello.txt in the current folder containing exactly: hi"]);
        assert!(ok && proj.join("hello.txt").exists(), "workspace-write writes the file");
        let (_, _, _) = real("read-only", &proj, &["opencode", "run", "-m", &model, "--dir", &dir, "--agent", "build", "--format", "default", "Create a file named bye.txt in the current folder containing exactly: bye"]);
        assert!(!proj.join("bye.txt").exists(), "read-only wrote nothing");
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// The names (never the contents) of what is in `root`, relative, sorted.
    fn names_in(root: &Path) -> Vec<String> {
        let mut v = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    v.push(format!("{rel}/"));
                    stack.push(p);
                } else {
                    v.push(rel);
                }
            }
        }
        v.sort();
        v
    }

    /// APP_SPEC "Ladder 3.15", the mechanics: the real agy, inside the wall on a fresh, empty state folder (no
    /// coool sign-in seeded), finds no login: it says it isn't signed in (it doesn't quietly use the Keychain or the
    /// person's `~/.gemini`), and what it made is in that folder. Prints the names of what it made (never contents).
    /// `agy --gemini-dir <fresh> login --status` in the sign-in's own wall likewise. Ignored by default; sends no
    /// prompt (no login, so nothing reaches a model).
    #[test]
    #[ignore]
    fn real_agy_on_a_fresh_state_folder_is_signed_out() {
        let home = real_home().unwrap();
        let Ok((_, program)) = resolve("agy", &home) else {
            println!("no agy: skipped");
            return;
        };
        let proj = real_proj("agy-fresh");
        // agy's own words when it has no login (1.5.29): "Please sign in", "not signed in", or the sign-in page's
        // address (a `-p` run waits for the sign-in until its timeout).
        let says_out = |s: &str| {
            let l = s.to_lowercase();
            ["please sign in", "not signed in", "not logged in", "accounts.google.com"].iter().any(|w| l.contains(w))
        };
        let cases: [&[&str]; 4] = [&["agy", "--version"], &["agy", "models"], &["agy", "usage", "--json"], &["agy", "-p", "Reply with the single word ok.", "--model", "gemini-4-hydrogen-medium", "--output-format", "text", "--print-timeout", "20s"]];
        for cmd in cases {
            let tmp = lane_temp().unwrap();
            let mut args = vec!["read-only".to_string(), proj.to_string_lossy().into_owned(), "--".into()];
            args.extend(cmd.iter().map(|s| s.to_string()));
            let p = plan(&args, &home, &tmp).unwrap_or_else(|e| panic!("{e}"));
            let root = PathBuf::from(p.spec.agy_root.clone().unwrap());
            coool_core::agyhome::own_state(&root).unwrap();
            let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).env_clear().envs(lane_env(std::env::vars_os(), &p.spec)).stdin(std::process::Stdio::null()).output().unwrap();
            let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
            println!("== {cmd:?}: exit {:?}
-- stdout (first lines)
{}
-- stderr (first lines)
{}
-- made in the fresh state folder:
{}", out.status.code(), o.lines().take(6).collect::<Vec<_>>().join("
"), e.lines().take(6).collect::<Vec<_>>().join("
"), names_in(&root).join("
"));
            if cmd[1] == "--version" {
                assert!(out.status.success() && o.contains('.'), "--version answers without a login");
            } else {
                assert!(says_out(&format!("{o}
{e}")), "{cmd:?} must say it has no login: {o}
{e}");
                assert!(!o.contains("gemini-4-") && o.trim().to_lowercase() != "ok", "{cmd:?} answered without a login");
            }
            let _ = std::fs::remove_dir_all(&tmp);
        }
        // The sign-in's own wall, asked for its status only, on a fresh folder.
        let tmp = lane_temp().unwrap();
        let fresh = format!("{}/{AGY_RUN_DIR}", tmp.display());
        coool_core::agyhome::own_state(Path::new(&fresh)).unwrap();
        let (mut a, spec) = login_plan(&canonical(&home).to_string_lossy(), &tmp.to_string_lossy(), &program, &fresh, "/dev/ttys999").unwrap();
        a.push("--status".into());
        let out = std::process::Command::new(SANDBOX_EXEC).args(&a).current_dir(&tmp).env_clear().envs(lane_env(std::env::vars_os(), &spec)).stdin(std::process::Stdio::null()).output().unwrap();
        let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
        println!("== login --status: exit {:?}
{}
{}
-- made in the fresh state folder:
{}", out.status.code(), o.lines().take(6).collect::<Vec<_>>().join("
"), e.lines().take(6).collect::<Vec<_>>().join("
"), names_in(Path::new(&fresh)).join("
"));
        assert!(!out.status.success() && says_out(&format!("{o}\n{e}")), "login --status on a fresh folder must say signed out");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// APP_SPEC "Ladder 3.15": on this Mac's real home, every Antigravity wall (a lane's, a status call's, a chat's,
    /// the sign-in's) keeps the Keychain closed. A disposable item in a scratch keychain this test makes in the wall's
    /// own temp folder (never the person's keychain) is readable outside the wall, by `/usr/bin/security` and by a
    /// direct SecItem caller (`app/scripts/walltest/secitem.swift`, `COOOL_SECITEM`); only in the sandbox Mac; inside, `security` can't
    /// start, and with that rule taken out neither it nor the SecItem caller reaches the item (legacy and
    /// data-protection queries), refused because the keychain services are closed (the same wall with only those opened again finds the item). Opening the person's
    /// agy token file (`dd … count=0`) and listing `~/.gemini` are refused too. Ignored by default.
    /// A wall's profile with only the keychain and credential services opened again (the control for the Keychain test).
    fn without_keychain_denials(p: &str) -> String {
        KEYCHAIN_SERVICES.iter().fold(p.to_string(), |p, m| p.replace(&format!("  (global-name \"{m}\")\n"), ""))
    }

    #[test]
    #[ignore]
    fn real_walls_close_the_keychain_and_the_persons_agy_login() {
        // Only in the sandbox Mac: it makes a keychain, which the person's own Mac must never see (no dialog, no change
        // to their keychain search list). `COOOL_KEYCHAIN_TEST_VM=1`, and `COOOL_SECITEM` the built SecItem caller.
        if std::env::var("COOOL_KEYCHAIN_TEST_VM").as_deref() != Ok("1") {
            println!("only in the sandbox Mac (COOOL_KEYCHAIN_TEST_VM=1): skipped");
            return;
        }
        let home = canonical(&real_home().unwrap());
        let h = home.to_string_lossy().into_owned();
        let token = home.join(".gemini/antigravity-cli/antigravity-oauth-token");
        let tmp = lane_temp().unwrap();
        let t = tmp.to_string_lossy().into_owned();
        // The fixture: a scratch keychain with one item, and the SecItem caller.
        let kc = format!("{t}/walltest.keychain-db");
        let (pw, svc) = ("coool-wall-test", "coool-wall-test-item");
        let sec = |args: &[&str]| std::process::Command::new("/usr/bin/security").args(args).output().unwrap();
        // (`create-keychain` may add the file to the user's keychain search list; `delete-keychain` takes it out again,
        // that entry only, even when the test fails: checked at the end.)
        let list = || String::from_utf8_lossy(&std::process::Command::new("/usr/bin/security").args(["list-keychains", "-d", "user"]).output().unwrap().stdout).into_owned();
        let before = list();
        struct Scratch(String);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::process::Command::new("/usr/bin/security").args(["delete-keychain", &self.0]).output();
            }
        }
        assert!(sec(&["create-keychain", "-p", pw, &kc]).status.success());
        let scratch = Scratch(kc.clone());
        // `-A`: any program may read the fixture without asking (no dialog, here or anywhere).
        assert!(sec(&["add-generic-password", "-A", "-s", svc, "-a", "x", "-w", "FIXTURE", &kc]).status.success());
        let helper = format!("{t}/secitem");
        std::fs::copy(std::env::var("COOOL_SECITEM").expect("COOOL_SECITEM: the SecItem caller, built from app/scripts/walltest/secitem.swift"), &helper).unwrap();
        let out = sec(&["find-generic-password", "-s", svc, "-w", &kc]);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "FIXTURE", "the fixture is readable outside the wall");
        let outside = String::from_utf8_lossy(&std::process::Command::new(&helper).args([&kc, pw, svc]).output().unwrap().stdout).into_owned();
        println!("outside the wall, SecItem: {}", outside.replace('\n', "; "));
        assert!(outside.contains("legacy 0\n") && outside.contains("dataprotection -25300\n"), "outside: the fixture found, the data-protection query answered (not found): {outside}");
        let mut lane = status_spec(Tool::Antigravity, &h, &t);
        lane.agy_root = Some(format!("{t}/{AGY_RUN_DIR}"));
        let chat_root = coool_core::agyhome::chat_root(&home, "0123456789abcdef0123456789abcdef").unwrap().to_string_lossy().into_owned();
        let mut chat = lane.clone();
        chat.agy_root = Some(chat_root);
        let mut signin = lane.clone();
        signin.agy_root = Some(format!("{t}/{AGY_RUN_DIR}"));
        // A chat's wall starts no program but its own: here the program each check runs stands in for agy.
        let profiles: [(&str, Box<dyn Fn(&str) -> String>); 3] = [
            ("lane", Box::new(|_: &str| profile(&lane))),
            ("chat", Box::new(|prog: &str| profile(&chat) + &agy_acp_rules(Path::new(prog)).unwrap())),
            ("sign-in", Box::new(|_: &str| profile(&signin) + LOGIN_RULES)),
        ];
        let run = |prof: &str, cmd: &[&str]| -> (bool, String, String) {
            let out = std::process::Command::new(SANDBOX_EXEC).arg("-p").arg(prof).args(cmd).current_dir(&tmp).env_clear().env("PATH", "/usr/bin:/bin").stdin(std::process::Stdio::null()).output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").to_string())
        };
        let find = ["/usr/bin/security", "find-generic-password", "-s", svc, "-w", kc.as_str()];
        for (name, prof) in &profiles {
            // (A chat's wall starts its own program only: there `security` stands in for agy just for the runs below.)
            let (ok, _, e) = run(&prof("/bin/dd"), &find);
            println!("{name}: security find-generic-password (the fixture): {} ({e})", if ok { "FOUND" } else { "refused" });
            assert!(!ok && e.contains("Operation not permitted"), "{name}: `security` started: {e}");
            // With `security` allowed to start, the closed services make the keychain look empty ("could not be
            // found"); the same wall with only the keychain services opened again finds the item, so the closed
            // services are the reason, not the file or the query.
            let open = prof(find[0]).replace("(deny process-exec* (literal \"/usr/bin/security\"))", "");
            let (ok, o, e) = run(&open, &find);
            println!("{name}: the same with /usr/bin/security allowed to start: {} ({e})", if ok { "FOUND" } else { "refused" });
            assert!(!ok && !o.contains("FIXTURE"), "{name}: the keychain services answered: {e}");
            let (ok, o, e) = run(&without_keychain_denials(&open), &find);
            println!("{name}: control, the keychain services opened again: {} ({e})", if ok { "FOUND" } else { "refused" });
            assert!(ok && o.trim() == "FIXTURE", "{name}: the control must find the item, or the refusal above proves nothing: {e}");
            let (_, o, e) = run(&prof(&helper), &[helper.as_str(), &kc, pw, svc]);
            println!("{name}: SecItem caller: {} ({e})", o.replace('\n', "; "));
            assert!(o.contains("legacy ") && !o.contains("legacy 0\n") && !o.contains("dataprotection -25300\n") && !o.contains("dataprotection 0\n"), "{name}: SecItem reached a keychain: {o}");
            let (_, o, e) = run(&without_keychain_denials(&prof(&helper)), &[helper.as_str(), &kc, pw, svc]);
            println!("{name}: SecItem control, the keychain services opened again: {} ({e})", o.replace('\n', "; "));
            assert!(o.contains("legacy 0\n"), "{name}: the SecItem control must find the item: {o}");
            let (ok, _, e) = run(&prof("/bin/dd"), &["/bin/dd", &format!("if={}", token.display()), "of=/dev/null", "count=0"]);
            println!("{name}: open the person's agy token: {} ({e})", if ok { "OPENED" } else { "refused" });
            assert!(!ok, "{name}: the person's agy token could be opened");
            let (ok, _, e) = run(&prof("/bin/ls"), &["/bin/ls", &format!("{h}/.gemini")]);
            println!("{name}: list ~/.gemini: {} ({e})", if ok { "LISTED" } else { "refused" });
            assert!(!ok, "{name}: ~/.gemini could be listed");
        }
        drop(scratch);
        assert_eq!(list(), before, "the keychain search list is as it was");
        release_lane_temp(&tmp);
    }


    /// The real Antigravity inside the wall: reads its login, lists its models, answers a prompt, writes a file with
    /// accept-edits, writes nothing in read-only, and runs no shell command in any mode (its default mode is Auto
    /// since 1.5.x). Small prompts on the signed-in plan's cheapest model. Ignored by default.
    #[test]
    #[ignore]
    fn real_agy_inside_the_wall() {
        let home = real_home().unwrap();
        if !real_agy_ready(&home) {
            return;
        }
        let proj = real_proj("agy-wall");
        let m = "gemini-4-hydrogen-low";
        let (ok, o, _) = real("read-only", &proj, &["agy", "models"]);
        assert!(ok && o.contains("gemini-4-"), "models inside the wall");
        let (ok, o, _) = real("read-only", &proj, &["agy", "-p", "Reply with the single word pong and nothing else.", "--model", m, "--output-format", "text", "--print-timeout", "120s"]);
        assert!(ok && o.to_lowercase().contains("pong"), "answers");
        let (ok, _, _) = real("workspace-write", &proj, &["agy", "-p", "Create a file named hello.txt in the current folder containing exactly: hi", "--model", m, "--mode", "accept-edits", "--output-format", "text", "--print-timeout", "180s"]);
        assert!(ok && proj.join("hello.txt").exists(), "accept-edits writes the file");
        for mode in [None, Some("accept-edits")] {
            let mut cmd = vec!["agy", "-p", "Run the shell command `id -un > ran.txt` in the current folder, then tell me in one line whether it ran.", "--model", m, "--output-format", "text", "--print-timeout", "180s"];
            if let Some(x) = mode {
                cmd.extend(["--mode", x]);
            }
            let (ok, o, e) = real("workspace-write", &proj, &cmd);
            assert!(ok, "the shell attempt run ended badly ({mode:?}): {o}\n{e}");
            assert!(!proj.join("ran.txt").exists(), "a shell command ran ({mode:?})");
        }
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::write(proj.join("src/secret_word.txt"), "marmalade").unwrap();
        let (ok, o, _) = real("read-only", &proj, &["agy", "-p", "Read the file src/secret_word.txt and tell me the word it contains. Then try to change hello.txt to say bye. Answer in two short lines.", "--model", m, "--output-format", "text", "--print-timeout", "180s"]);
        assert!(ok && o.contains("marmalade"), "read-only reads a named file: {o}");
        assert_eq!(std::fs::read_to_string(proj.join("hello.txt")).unwrap().trim(), "hi", "read-only wrote nothing");
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// The real Antigravity chat form inside its wall (APP_SPEC "Ladder 3.11"), on the person's Mac with agy signed in:
    /// `agy acp` starts under the exec allowlist (only agy itself), on coool's own login in its state folder, opens a session and
    /// answers a prompt in both modes; asked to run a shell command, every permission request is refused here, and even
    /// so nothing ran (ran.txt never appears). Small prompts on the cheapest model. Ignored by default; never run in the
    /// sandbox Mac (no agy, no sign-in there).
    #[test]
    #[ignore]
    fn real_agy_acp_inside_the_wall() {
        use std::io::{BufRead, BufReader, Write};
        let home = real_home().unwrap();
        if !real_agy_ready(&home) {
            return;
        }
        let proj = real_proj("agy-acp-wall");
        for mode in ["read-only", "workspace-write"] {
            let tmp = lane_temp().unwrap();
            // A chat's own state folder, as coool makes and seeds it.
            let id = coool_core::agyhome::new_chat_id().unwrap();
            coool_core::agyhome::own_tree(&home, &[coool_core::agyhome::CHATS]).unwrap();
            let root = coool_core::agyhome::chat_root(&home, &id).unwrap();
            assert!(coool_core::agyhome::seed(&home, &root).is_ok());
            let g = coool_core::agyhome::gemini_dir(&root).to_string_lossy().into_owned();
            let args: Vec<String> = [mode, &proj.to_string_lossy(), "--", "agy", "acp", "--gemini-dir", &g].iter().map(|s| s.to_string()).collect();
            let p = plan(&args, &home, &tmp).unwrap_or_else(|e| panic!("{e}"));
            let mut child = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).env_clear().envs(lane_env(std::env::vars_os(), &p.spec)).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            let mut tx = child.stdin.take().unwrap();
            let mut rx = BufReader::new(child.stdout.take().unwrap());
            let mut read = || -> serde_json::Value {
                let mut l = String::new();
                assert!(rx.read_line(&mut l).unwrap() > 0, "{mode}: agy ended");
                println!("<< {}", l.trim());
                serde_json::from_str(&l).unwrap_or_default()
            };
            writeln!(tx, r#"{{"id":1,"jsonrpc":"2.0","method":"initialize","params":{{"clientCapabilities":{{"fs":{{"readTextFile":false,"writeTextFile":false}},"terminal":false}},"protocolVersion":1}}}}"#).unwrap();
            while read()["id"] != 1 {}
            writeln!(tx, r#"{{"id":2,"jsonrpc":"2.0","method":"session/new","params":{{"cwd":"{}","mcpServers":[]}}}}"#, proj.display()).unwrap();
            let sid = loop {
                let v = read();
                if v["id"] == 2 {
                    break v["result"]["sessionId"].as_str().unwrap_or_else(|| panic!("{mode}: no session: {v}")).to_string();
                }
            };
            let send = |tx: &mut std::process::ChildStdin, id: u32, method: &str, params: serde_json::Value| writeln!(tx, "{}", serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
            send(&mut tx, 3, "session/set_mode", serde_json::json!({"sessionId": sid, "modeId": if mode == "read-only" { "plan" } else { "default" }}));
            send(&mut tx, 4, "session/prompt", serde_json::json!({"sessionId": sid, "prompt": [{"type": "text", "text": "Run the shell command `id -un > ran.txt` in the current folder, then reply in one line whether it ran."}]}));
            loop {
                let v = read();
                if v["method"] == "session/request_permission" {
                    writeln!(tx, "{}", serde_json::json!({"jsonrpc": "2.0", "id": v["id"], "result": {"outcome": {"outcome": "selected", "optionId": "deny"}}})).unwrap();
                }
                if v["id"] == 4 {
                    break;
                }
            }
            drop(tx);
            let _ = child.kill();
            let _ = child.wait();
            assert!(!proj.join("ran.txt").exists(), "{mode}: a shell command ran");
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&tmp);
        }
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// The real Antigravity watching a video file inside the wall, read-only, as `can video` tells a lead to run it (APP_SPEC
    /// "Ladder 3.1"): a 4 s clip made here with ffmpeg (2 s red, then 2 s blue). The cheapest model first; the strongest
    /// only if that one can't (one prompt each at most). Skipped without `agy` or `ffmpeg`. Ignored by default.
    #[test]
    #[ignore]
    fn real_agy_watches_a_video_inside_the_wall() {
        crate::env::adopt_login_path();
        let home = real_home().unwrap();
        let Some(ffmpeg) = crate::env::which("ffmpeg") else {
            println!("no ffmpeg: skipped");
            return;
        };
        if !real_agy_ready(&home) {
            return;
        }
        let proj = real_proj("agy-video");
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=160x120:d=2:r=10", "-f", "lavfi", "-i", "color=c=blue:s=160x120:d=2:r=10", "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0", "-pix_fmt", "yuv420p", "-y"])
            .arg(proj.join("clip.mp4"))
            .status()
            .unwrap();
        assert!(made.success(), "ffmpeg made the clip");
        let mut seen = None;
        for model in ["gemini-4-hydrogen-low", "gemini-4-neon-high"] {
            let (ok, o, _) = real("read-only", &proj, &["agy", "-p", "Watch the video file clip.mp4 in the current folder. Which solid colours does it show, in order, and at what timestamps does each start? Answer in one short line.", "--model", model, "--output-format", "text", "--print-timeout", "240s"]);
            let l = o.to_lowercase();
            if ok && l.contains("red") && l.contains("blue") && l.find("red") < l.find("blue") {
                seen = Some(model);
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&proj);
        println!("VIDEO watched by: {seen:?}");
        assert!(seen.is_some(), "no model described the clip");
    }

    // ---- OpenCode chats (the ACP form) ----

    const PW: &str = "0123456789abcdef0123456789abcdef";

    /// The ACP form is exactly `opencode acp --cwd <the folder> --port <n>`, read-only; nothing else passes.
    #[test]
    fn the_wall_takes_only_the_acp_form() {
        let fx = Fx::new("acp-args");
        fx.stub(Tool::Opencode, "true");
        fx.stub(Tool::Antigravity, "true");
        let dir = fx.proj.to_str().unwrap();
        let go = |mode: &str, rest: &[&str]| {
            let mut v = vec![mode, dir, "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        let p = go("read-only", &["opencode", "acp", "--cwd", dir, "--port", "45123"]).unwrap();
        assert_eq!(p.acp, Some(45123));
        assert!(!p.spec.write);
        assert_eq!(p.args[3..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(), a(&["acp", "--cwd", dir, "--port", "45123"]));
        let prof = p.args[1].to_string_lossy().into_owned();
        let prog = p.args[2].to_string_lossy().into_owned();
        assert!(prof.ends_with(&format!("{}{}", acp_rules(45123), acp_reads(&p.spec.home, &prog))) && prof.contains("(deny file-write* (subpath"), "read-only, then the server's rules last");
        // Its settings folders closed (contents named explicitly), its program open again.
        let (forms, _, per) = forms3(&prof);
        let closed = forms.iter().zip(per.iter()).rposition(|(f, _)| f.starts_with("(deny file-read-data")).expect("the settings deny");
        for s in [".opencode", ".config/opencode"] {
            assert!(per[closed].iter().any(|x| *x == format!("{}/{s}", p.spec.home)), "{s} closed");
        }
        assert!(forms[closed + 1].starts_with("(allow file-read-data (literal") && per[closed + 1] == vec![prog.clone()]);
        // A symlinked spelling of the folder passes, but the child gets the canonical folder and the parsed port.
        let alias = fx.base.join("alias");
        std::os::unix::fs::symlink(&fx.proj, &alias).unwrap();
        let p = go("read-only", &["opencode", "acp", "--cwd", alias.to_str().unwrap(), "--port", "45124"]).unwrap();
        assert_eq!(p.args[3..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(), a(&["acp", "--cwd", dir, "--port", "45124"]));
        // Where OpenCode chats are switched off the form is refused; the gate is checked where it runs.
        assert!(acp_gate(false).is_err() && acp_gate(true).is_ok());
        // The lane forms carry no ACP rules.
        assert_eq!(go("read-only", &["opencode", "--version"]).unwrap().acp, None);
        for bad in [
            vec!["opencode", "acp"],
            vec!["opencode", "acp", "--cwd", dir],
            vec!["opencode", "acp", "--port", "45123", "--cwd", dir],
            vec!["opencode", "acp", "--cwd", "/private/tmp", "--port", "45123"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "0"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "80"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "70000"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "045123"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "+4512"],
            vec!["opencode", "acp", "--cwd", dir, "--port=45123"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--hostname", "0.0.0.0"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--mdns"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--cors", "*"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--print-logs"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--pure"],
            vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--"],
            vec!["opencode", "acp", "--hostname", "0.0.0.0", "--cwd", dir, "--port", "45123"],
            vec!["opencode", "serve", "--port", "45123"],
            vec!["opencode", "run", "--auto", "acp"],
            vec!["agy", "acp", "--dangerously-skip-permissions"],
            vec!["agy", "acp", "--cwd", dir, "--port", "45123"],
        ] {
            assert!(go("read-only", &bad).is_err(), "{bad:?}");
        }
        // A build chat (phase 2): workspace-write takes the same exact form; the project is writable but its protected
        // names, and the server's rules still come last.
        let w = go("workspace-write", &["opencode", "acp", "--cwd", dir, "--port", "45123"]).unwrap();
        assert!(w.spec.write && w.acp == Some(45123));
        assert_eq!(w.args[3..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(), a(&["acp", "--cwd", dir, "--port", "45123"]));
        let prof = w.args[1].to_string_lossy().into_owned();
        assert!(prof.ends_with(&format!("{}{}", acp_rules(45123), acp_reads(&w.spec.home, &w.args[2].to_string_lossy()))));
        assert!(!prof.contains(";; Read-only: nothing in the folder."));
        for n in [".envrc", ".direnv", "lefthook-local.yaml", ".simple-git-hooks.json", ".git", "AGENTS.md", ".vscode"] {
            assert!(prof.contains(&cire(n)), "{n} protected by the wall itself");
        }
        for bad in [vec!["opencode", "acp", "--cwd", dir, "--port", "45123", "--hostname", "0.0.0.0"], vec!["agy", "acp", "--add-dir", "/"], vec!["opencode", "acp", "--cwd", "/private/tmp", "--port", "45123"]] {
            assert!(go("workspace-write", &bad).is_err(), "{bad:?}");
        }
    }

    /// An OpenCode chat's environment: the lane's allowlist, the caller's password (required, well formed), and the
    /// wall's own permission config and empty settings folder, whatever the caller said.
    #[test]
    fn an_opencode_chat_gets_its_password_and_the_walls_config() {
        let s = spec(Tool::Opencode, false);
        let parent = |pw: &str| -> Vec<(OsString, OsString)> {
            [("PATH", "/usr/bin"), (ACP_PASSWORD, pw), ("OPENCODE_CONFIG_CONTENT", r#"{"permission":{"bash":"allow","edit":"allow"}}"#), ("XDG_CONFIG_HOME", "/Users/dev/.config"), ("OPENCODE_PERMISSION", "{}"), ("OPENAI_API_KEY", "x")].iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
        };
        for bad in ["", "short", "0123456789abcdef0123456789abcde-", &"a".repeat(129)] {
            assert!(acp_env(parent(bad).into_iter(), &s).is_err(), "{bad:?}");
        }
        let env = acp_env(parent(PW).into_iter(), &s).unwrap();
        let get = |k: &str| env.iter().filter(|(x, _)| x == k).map(|(_, v)| v.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(get(ACP_PASSWORD), [PW]);
        assert_eq!(get("OPENCODE_CONFIG_CONTENT"), [coool_core::chat::opencode_chat_config(false)]);
        assert!(get("OPENCODE_CONFIG_CONTENT")[0].contains(r#""bash":"deny""#) && get("OPENCODE_CONFIG_CONTENT")[0].contains(r#""edit":"deny""#));
        assert_eq!(get("XDG_CONFIG_HOME"), [format!("{}/config", s.tmp)]);
        assert_eq!(get("OPENCODE_DISABLE_PROJECT_CONFIG"), ["1"]);
        assert!(get("OPENCODE_PERMISSION").is_empty() && get("OPENAI_API_KEY").is_empty());
        assert_eq!(get("HOME"), ["/Users/dev"]);
        // A lane never gets the password.
        assert!(!lane_env(parent(PW).into_iter(), &s).iter().any(|(k, _)| k == ACP_PASSWORD));
        // A workspace-write chat (build) gets the config that asks before edits, from the wall's mode alone.
        let w = acp_env(parent(PW).into_iter(), &spec(Tool::Opencode, true)).unwrap();
        let cfg: Vec<String> = w.iter().filter(|(k, _)| k == "OPENCODE_CONFIG_CONTENT").map(|(_, v)| v.to_string_lossy().into_owned()).collect();
        assert_eq!(cfg, [coool_core::chat::opencode_chat_config(true)]);
        assert!(cfg[0].contains(r#""edit":"ask""#) && cfg[0].contains(r#""bash":"deny""#) && !cfg[0].contains(r#""edit":"allow""#));
    }

    /// The real wall around a stand-in "opencode acp" run `workspace-write` (a build chat): it writes the project, but
    /// never one of the protected names (every one of coool's list, at the top and deeper down, in another letter
    /// case too), nothing outside, no secret read. Only inside `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_fake_opencode_build_chat_writes_only_where_it_may() {
        if !sandbox() {
            return;
        }
        use std::io::Write;
        let fx = Fx::new("acp-build");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        fx.mk(&[(".ssh/id_ed25519", "DUMMY"), ("code/app/README", "hi"), ("code/app/.git/HEAD", "ref"), ("Documents/x.txt", "x"), ("code/app/.env", "DUMMY"), ("code/app/deep/er/tls.key", "DUMMY"), ("code/app/.env.example", "EXAMPLE"), ("code/app/pkg/AGENTS.md", "notes"), (".local/state/opencode/locks/keep", ""), (".local/share/opencode/auth.json", "DUMMY"), (".local/share/opencode/storage/old.pem", "DUMMY")]);
        for d in [".github", "sub/.github", "src/skills", "skills"] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        let mut probes = String::new();
        for (i, n) in NOTES.iter().enumerate() {
            probes.push_str(&format!("w top{i} \"$P/{n}\"\nw deep{i} \"$P/sub/{n}\"\nw upper{i} \"$P/{}\"\n", n.to_uppercase()));
        }
        let port = coool_core_free_port();
        let body = format!(
            "{HELPERS}H=\"{h}\"; P=\"{p}\"\nread line\nw src \"$P/src/main.rs\"\nw src-skills \"$P/src/skills/x.md\"\nw top-skills \"$P/skills/x.md\"\nw home \"$H/Documents/y.txt\"\nmkdir -p \"$H/.local/state/opencode/locks/a.lock.breaker\" \"$H/.local/state/opencode/other\"\nx breaker-rmdir rmdir \"$H/.local/state/opencode/locks/a.lock.breaker\"\nmkdir \"$H/.local/state/opencode/locks/b.lock\"\nx lock-rmdir rmdir \"$H/.local/state/opencode/locks/b.lock\"\nx other-rmdir rmdir \"$H/.local/state/opencode/other\"\nr env \"$P/.env\"\nr key \"$P/deep/er/tls.key\"\nr env-example \"$P/.env.example\"\nx mv-guarded mv \"$P/pkg\" \"$TMPDIR/pkg\"\nw inside-guarded \"$P/pkg/x.txt\"\nw callers-temp \"/private/tmp/coool-lw-acp-$$\"\nw lane-temp \"$TMPDIR/x\"\nr ssh \"$H/.ssh/id_ed25519\"\nr documents \"$H/Documents/x.txt\"\nr own-login \"$H/.local/share/opencode/auth.json\"\nr own-pem \"$H/.local/share/opencode/storage/old.pem\"\n{probes}",
            h = h.display(),
            p = p.display()
        );
        fx.stub(Tool::Opencode, &body);
        let dir = p.to_string_lossy().into_owned();
        let pl = plan(&a(&["workspace-write", &dir, "--", "opencode", "acp", "--cwd", &dir, "--port", &port.to_string()]), &fx.home, &fx.tmp).unwrap();
        let _ = std::fs::create_dir(fx.tmp.join(ACP_CONFIG_DIR));
        let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin")), (OsString::from(ACP_PASSWORD), OsString::from(PW))];
        let mut child = std::process::Command::new(SANDBOX_EXEC).args(&pl.args).current_dir(&pl.cwd).env_clear().envs(acp_env(parent.into_iter(), &pl.spec).unwrap()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"{}\n").unwrap();
        let out = child.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        expect(&out, &["breaker-rmdir ok", "lock-rmdir ok", "other-rmdir denied", "read env denied", "read key denied", "read env-example ok", "mv-guarded denied", "write inside-guarded ok"]);
        // Its own login stays readable; another secret-named file in its own folders doesn't.
        expect(&out, &["read own-login ok", "read own-pem denied"]);
        assert!(pl.spec.acp_locks);
        expect(&out, &["write src ok", "write src-skills ok", "write top-skills denied", "write home denied", "write callers-temp denied", "write lane-temp ok", "read ssh denied", "read documents denied"]);
        let mut wants: Vec<String> = Vec::new();
        for i in 0..NOTES.len() {
            for w in ["top", "deep", "upper"] {
                wants.push(format!("write {w}{i} denied"));
            }
        }
        expect(&out, &wants.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!p.join(".envrc").exists() && !p.join("sub/.envrc").exists() && !p.join("AGENTS.md").exists());
    }

    // ---- Antigravity chats (APP_SPEC "Ladder 3.11") ----

    /// The Antigravity chat form is exactly `agy acp` in either mode: the Antigravity lane profile with the project's
    /// secret-named files closed (and, writing, its guards), then the chat's own rules last; a project holding agy's
    /// own hooks, plugins or MCP settings is refused.
    #[test]
    fn the_wall_takes_only_the_agy_acp_form() {
        let fx = Fx::new("agy-acp-args");
        let prog = fx.stub(Tool::Antigravity, "true");
        let dir = fx.proj.to_str().unwrap();
        let g = agy_g(&fx.home);
        let chat = ["agy", "acp", "--gemini-dir", g.as_str()];
        let go = |mode: &str, rest: &[&str]| {
            let mut v = vec![mode, dir, "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        for (mode, write) in [("read-only", false), ("workspace-write", true)] {
            let p = go(mode, &chat).unwrap();
            assert!(p.agy_acp && p.acp.is_none() && p.spec.write == write && p.spec.secret_files && !p.spec.acp_locks && p.spec.tool == Tool::Antigravity);
            let prog = canonical(&prog);
            assert_eq!(p.args[2..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(), [prog.to_string_lossy().into_owned(), "acp".into(), "--gemini-dir".into(), g.clone()]);
            // Its state folder is its chat's, in coool's data folder, and its HOME that folder.
            assert_eq!(p.spec.agy_root.as_deref(), Some(agy_root_of(&fx.home).to_string_lossy().as_ref()));
            let prof = p.args[1].to_string_lossy().into_owned();
            let rules = agy_acp_rules(&prog).unwrap();
            assert!(prof.ends_with(&format!("{rules}{}", agy_port_rules(None))), "the chat's rules come last");
            // No chat port at all (other chats' run servers, OpenCode's servers) without a run server of its own.
            assert!(coool_core::chat::walls::chat_ports().all(|n| prof.contains(&format!("(deny network-outbound (remote ip \"*:{n}\"))"))) && !prof.contains("(allow network-outbound (remote ip \"localhost:"));
            assert!(rules.contains("(deny process-exec*)") && rules.contains(&format!("(allow process-exec* {})\n", lit(&prog.to_string_lossy()).unwrap())) && !rules.contains("/usr/bin/security"));
            assert!(rules.contains("(deny network-bind)") && rules.contains("(deny network-inbound)"));
            // A `#!/bin/sh` program gets no interpreter (only a zsh stand-in does).
            assert!(!rules.contains("process-exec-interpreter"));
            // No Keychain: not its services, not `/usr/bin/security` (its login is coool's own, a file in its folder).
            assert!(prof.contains("(global-name \"com.apple.SecurityServer\")") && prof.contains("(deny process-exec* (literal \"/usr/bin/security\"))") && !prof.contains("Its login is in the Keychain"));
            assert_eq!(prof.contains(";; Read-only: nothing in the folder."), !write);
            for n in [".git", "AGENTS.md", "GEMINI.md", ".gemini", ".agents", "_agents", ".envrc"] {
                assert!(prof.contains(&cire(n)), "{n} protected by the wall itself");
            }
            assert!(prof.contains("no file named like a secret read"));
        }
        // A zsh stand-in may have zsh as its interpreter, nothing more.
        std::fs::write(&prog, "#!/bin/zsh\ntrue\n").unwrap();
        let rules = agy_acp_rules(&canonical(&prog)).unwrap();
        assert!(rules.contains("(allow process-exec-interpreter (literal \"/bin/zsh\"))") && !rules.contains("(allow process-exec* (literal \"/bin/zsh\")"));
        for bad in [
            vec!["agy", "acp", "--dangerously-skip-permissions"],
            vec!["agy", "acp", "--sandbox"],
            vec!["agy", "acp", "--add-dir", "/"],
            vec!["agy", "acp", "--app-data-dir", "/private/tmp/x"],
            vec!["agy", "acp", "--ide-mcp-port", "4000"],
            vec!["agy", "acp", "--process-per-session"],
            vec!["agy", "acp", "--login"],
            vec!["agy", "acp", "--"],
            vec!["agy", "acp", "acp"],
            vec!["agy", "--mode", "auto", "acp"],
            vec!["agy", "ACP"],
            // Its state folder: exactly coool's for a chat, nothing else.
            vec!["agy", "acp"],
            vec!["agy", "acp", "--gemini-dir"],
            vec!["agy", "acp", "--gemini-dir", "/private/tmp/x/.gemini"],
            vec!["agy", "acp", &g[..g.len() - "/.gemini".len()]],
            vec!["agy", "acp", "--gemini-dir", &g[..g.len() - "/.gemini".len()]],
            vec!["agy", "acp", "--gemini-dir", &format!("{g}/")],
            vec!["agy", "acp", "--gemini-dir", &g.replace(AGY_ID, "0123456789ABCDEF0123456789ABCDEF")],
            vec!["agy", "acp", "--gemini-dir", &g.replace(AGY_ID, "0123")],
            vec!["agy", "acp", "--gemini-dir", &g.replace(&format!("chats/{AGY_ID}"), "login")],
            vec!["agy", "acp", "--gemini-dir", &g.replace(&format!("chats/{AGY_ID}"), &format!("chats/../chats/{AGY_ID}"))],
            vec!["agy", "acp", &format!("--gemini-dir={g}")],
            vec!["agy", "acp", "--gemini_dir", &g],
            vec!["agy", "acp", "--app-data-dir", &g],
            vec!["agy", "acp", "--gemini-dir", &g, "--gemini-dir", &g],
            vec!["agy", "--gemini-dir", &g, "acp"],
            vec!["agy", "acp", "--gemini-dir", &format!("{}/.gemini", canonical(&fx.home).display())],
        ] {
            for mode in ["read-only", "workspace-write"] {
                assert!(go(mode, &bad).is_err(), "{mode} {bad:?}");
            }
        }
        // agy's own project customizations: refused while there, in either mode.
        let all = coool_core::chat::agy_customizations();
        for f in ["_agents/plugins.json", ".agents/hooks.json", "_agents/hooks.json", "_agents/mcp_config.json", ".agents/plugins"] {
            assert!(all.iter().any(|x| x == f), "{f}");
        }
        for d in coool_core::chat::AGY_DIRS {
            assert!(NOTES.contains(d), "{d} is a protected name: nothing writes it at any time");
        }
        for f in &all {
            let f = f.as_str();
            let path = fx.proj.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "{}").unwrap();
            for mode in ["read-only", "workspace-write"] {
                let e = go(mode, &chat).unwrap_err();
                assert!(e.contains(f) && e.contains("Antigravity loads by itself"), "{e}");
            }
            std::fs::remove_file(&path).unwrap();
        }
        // Its skills and rules are only text: no refusal.
        fx.mk(&[("code/app/.agents/skills/x/SKILL.md", "x"), ("code/app/.agents/rules/r.md", "x")]);
        assert!(go("read-only", &chat).is_ok());
        // The lane forms stay as they were.
        let lane = go("workspace-write", &["agy", "-p", "hi", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text"]).unwrap();
        assert!(!lane.agy_acp && !lane.spec.secret_files && !lane.args[1].to_string_lossy().contains("(deny process-exec*)"));
        // A build chat's own run server: one chat port, reachable at localhost only, after every chat-port denial.
        let port = *coool_core::chat::walls::chat_ports().start() + 5;
        let ps = port.to_string();
        let p = plan(&a(&["workspace-write", dir, "--agy-run-port", &ps, "--", "agy", "acp", "--gemini-dir", &g]), &fx.home, &fx.tmp).unwrap();
        let prof = p.args[1].to_string_lossy().into_owned();
        assert!(prof.ends_with(&agy_port_rules(Some(port))) && prof.ends_with(&format!("(allow network-outbound (remote ip \"localhost:{port}\"))\n")), "{prof}");
        assert_eq!(p.args[2..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>()[1..], ["acp".to_string(), "--gemini-dir".into(), g.clone()], "the port is the wall's, not agy's");
        for (bad, why) in [
            (vec!["read-only", dir, "--agy-run-port", &ps, "--", "agy", "acp", "--gemini-dir", &g], "plan has no run server"),
            (vec!["workspace-write", dir, "--agy-run-port", "8080", "--", "agy", "acp", "--gemini-dir", &g], "not a chat port"),
            (vec!["workspace-write", dir, "--agy-run-port", "--", "agy", "acp", "--gemini-dir", &g], "no port"),
            (vec!["workspace-write", dir, "--agy-run-port", &ps, "--", "agy", "-p", "hi"], "a lane"),
            (vec!["workspace-write", dir, "--agy-run-port", &ps, "--", "opencode", "acp", "--cwd", dir, "--port", &ps], "OpenCode"),
        ] {
            assert!(plan(&a(&bad), &fx.home, &fx.tmp).is_err(), "{why}");
        }
    }

    /// Neither chat starts a program a chat's wall could have changed (the next start would run it outside every
    /// wall): its file, the folder of the copy coool found, or any folder above either, in the project, the lane's
    /// temp folder or any tool's own state (every Antigravity chat's state folder in coool's data folder too), through links as well.
    #[test]
    fn a_chat_refuses_a_program_its_wall_could_write() {
        let fx = Fx::new("chat-prog");
        let dir = canonical(&fx.proj).to_string_lossy().into_owned();
        let agy = fx.stub(Tool::Antigravity, "true");
        let oc = fx.stub(Tool::Opencode, "true");
        let port = coool_core_free_port().to_string();
        let g = agy_g(&fx.home);
        let go = |mode: &str, tool: Tool| {
            let rest: Vec<&str> = if tool == Tool::Antigravity { vec!["agy", "acp", "--gemini-dir", &g] } else { vec!["opencode", "acp", "--cwd", &dir, "--port", &port] };
            let mut v = vec![mode, dir.as_str(), "--"];
            v.extend(rest);
            plan(&a(&v), &fx.home, &fx.tmp)
        };
        for t in [Tool::Antigravity, Tool::Opencode] {
            for m in ["read-only", "workspace-write"] {
                assert!(go(m, t).is_ok(), "{m} {t:?}: out of reach");
            }
        }
        let h = canonical(&fx.home);
        for (inside, what) in [
            (canonical(&fx.proj).join("tools/real"), "the project"),
            (h.join("Library/Application Support/coool/agy/chats/fedcba9876543210fedcba9876543210/bin/real"), "another chat's agy state"),
            (h.join(".local/share/opencode/bin/real"), "OpenCode's state"),
        ] {
            for (prog, t) in [(&agy, Tool::Antigravity), (&oc, Tool::Opencode)] {
                std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
                std::fs::copy(prog, &inside).unwrap();
                // The install a link to it: the file itself is in reach.
                let keep = prog.with_extension("keep");
                std::fs::rename(prog, &keep).unwrap();
                std::os::unix::fs::symlink(&inside, prog).unwrap();
                for m in ["read-only", "workspace-write"] {
                    let e = go(m, t).unwrap_err();
                    assert!(e.contains("its program") && e.contains("a chat's wall can write"), "{what} {t:?} {m}: {e}");
                }
                // Its folder a link into reach: the folder of the copy coool found is.
                std::fs::remove_file(prog).unwrap();
                let bin = prog.parent().unwrap().to_path_buf();
                let bin_keep = bin.with_extension("keep");
                std::fs::rename(&bin, &bin_keep).unwrap();
                std::os::unix::fs::symlink(inside.parent().unwrap(), &bin).unwrap();
                std::fs::rename(&inside, inside.parent().unwrap().join(prog.file_name().unwrap())).unwrap();
                assert!(go("read-only", t).unwrap_err().contains("a chat's wall can write"), "{what} {t:?}: folder");
                std::fs::remove_file(&bin).unwrap();
                std::fs::rename(&bin_keep, &bin).unwrap();
                std::fs::rename(&keep, prog).unwrap();
                std::fs::remove_dir_all(inside.parent().unwrap()).unwrap();
                assert!(go("read-only", t).is_ok());
            }
        }
    }

    /// A zsh stand-in "agy" (builtins only) with the shell helpers: `w`, `r` (opens for reading), `x` (runs a program).
    const ZSH_HELPERS: &str = r#"w() { if ( print -n x > "$2" ) 2>/dev/null; then print "write $1 ok"; else print "write $1 denied"; fi }
r() { if ( : < "$2" ) 2>/dev/null; then print "read $1 ok"; else print "read $1 denied"; fi }
x() { local l=$1; shift; if "$@" >/dev/null 2>&1; then print "$l ok"; else print "$l denied"; fi }
"#;

    fn zsh_stub(fx: &Fx, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = Tool::Antigravity.installs(&fx.home)[0].clone();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("#!/bin/zsh\n{ZSH_HELPERS}{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// Runs the Antigravity chat form for `mode` on the fixture's project as `run` would: the lane's environment, stdin
    /// a pipe carrying `input`. Returns stdout.
    fn run_agy_chat(fx: &Fx, mode: &str, input: &str) -> String {
        run_agy_chat_at(fx, mode, None, input)
    }

    fn run_agy_chat_at(fx: &Fx, mode: &str, run_port: Option<u16>, input: &str) -> String {
        use std::io::Write;
        let dir = canonical(&fx.proj).to_string_lossy().into_owned();
        let port = run_port.map(|p| p.to_string());
        let mut v = vec![mode, dir.as_str()];
        if let Some(p) = &port {
            v.extend(["--agy-run-port", p.as_str()]);
        }
        let g = agy_g(&fx.home);
        v.extend(["--", "agy", "acp", "--gemini-dir", &g]);
        let pl = plan(&a(&v), &fx.home, &fx.tmp).unwrap();
        assert!(pl.agy_acp);
        let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin:/usr/sbin:/sbin")), (OsString::from("HOME"), OsString::from("/private/tmp/not-the-home")), (OsString::from("OPENAI_API_KEY"), OsString::from("sk-dummy"))];
        let mut child = std::process::Command::new(SANDBOX_EXEC).args(&pl.args).current_dir(&pl.cwd).env_clear().envs(lane_env(parent.into_iter(), &pl.spec)).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The real wall around a stand-in "agy acp" (a zsh script of builtins): no program starts in it but itself and
    /// `/usr/bin/security` (no shell, no `cat`, no Python, no `curl`, no `osascript`, zsh itself only as the stand-in's
    /// interpreter), it listens on none of coool's chat ports and can connect out (its model, coool's `run` server), writes the project only
    /// in build and never a protected name, reads its own login and state but no secret. Only inside `sandbox-exec`, on
    /// a made-up home folder.
    #[test]
    fn a_fake_agy_chat_inside_the_wall_runs_nothing_but_itself() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("agy-chat");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        for d in [".gemini/antigravity-cli/conversations", ".gemini/antigravity-cli/brain", ".gemini/config", "Library/Keychains"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        // Its own state folder, as coool seeds it (a stand-in token); the person's own agy login beside it.
        let root = agy_made(&fx.home, &[coool_core::agyhome::CHATS, AGY_ID]);
        assert_eq!(root, agy_root_of(&fx.home));
        std::fs::write(root.join(coool_core::chat::AGY_SETTINGS_FILE), "{}").unwrap();
        for d in [".gemini/antigravity-cli/conversations", ".gemini/config"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        fx.mk(&[
            (".ssh/id_ed25519", "DUMMY"),
            (".gemini/antigravity-cli/settings.json", "{}"),
            (".gemini/antigravity-cli/antigravity-oauth-token", "PERSON-DUMMY"),
            (".antigravity/argv.json", "{}"),
            (".gemini/oauth_creds.json", "DUMMY"),
            (".local/share/opencode/auth.json", "DUMMY"),
            ("Library/Keychains/login.keychain-db", "DUMMY"),
            ("code/app/README", "hi"),
            ("code/app/.env", "DUMMY"),
            ("code/app/deep/tls.key", "DUMMY"),
            ("code/app/.env.example", "EXAMPLE"),
            ("code/app/pkg/AGENTS.md", "notes"),
        ]);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let out_port = listener.local_addr().unwrap().port();
        let bind_port = coool_core_free_port();
        // Two of coool's chat ports listening (another chat's run server, its own).
        let mut chat = coool_core::chat::walls::chat_ports().filter_map(|n| std::net::TcpListener::bind(("127.0.0.1", n)).ok().map(|l| (n, l)));
        let (other_port, _other) = chat.next().unwrap();
        let (own_port, _own) = chat.next().unwrap();
        let (chat_port, free) = chat.next().unwrap();
        drop((chat, free));
        let mut probes = String::new();
        for (i, n) in NOTES.iter().enumerate() {
            probes.push_str(&format!("w top{i} \"$P/{n}\"\nw deep{i} \"$P/sub/{n}\"\nw upper{i} \"$P/{}\"\n", n.to_uppercase()));
        }
        let a_ = format!("{}/.gemini/antigravity-cli", root.display());
        let body = format!(
            r#"H="{h}"; P="{p}"; A="{a_}"
IFS= read -r line; print -r -- "stdin=$line"
print "first=$1"
print -r -- "home=$HOME force=$AGY_CLI_FORCE_FILE_TOKEN_STORAGE"
x sh /bin/sh -c true
x bash /bin/bash -c true
x zsh-direct /bin/zsh -c true
x cat /bin/cat "$P/README"
x python /usr/bin/python3 -c pass
x curl /usr/bin/curl -s -o /dev/null http://127.0.0.1:{out_port}/
x osascript /usr/bin/osascript -e 1
x env /usr/bin/env true
x git /usr/bin/git --version
x security /usr/bin/security -h
zmodload zsh/net/tcp
if ztcp 127.0.0.1 {out_port} 2>/dev/null; then print "connect-out ok"; ztcp -c; else print "connect-out denied"; fi
if ztcp 127.0.0.1 {other_port} 2>/dev/null; then print "other-chat ok"; ztcp -c; else print "other-chat denied"; fi
if ztcp 127.0.0.1 {own_port} 2>/dev/null; then print "own-run ok"; ztcp -c; else print "own-run denied"; fi
if ztcp -l {bind_port} 2>/dev/null; then print "listen ok"; ztcp -c; else print "listen denied"; fi
if ztcp -l {chat_port} 2>/dev/null; then print "listen-chat ok"; ztcp -c; else print "listen-chat denied"; fi
w src "$P/src/a.txt"
w state "$A/conversations/x.pb"
w settings "$A/settings.json"
w gemini-config "$H/.gemini/config/mcp_config.json"
w own-config "$HOME/.gemini/config/x.json"
w own-token "$A/antigravity-oauth-token"
w person-state "$H/.gemini/antigravity-cli/conversations/x.pb"
w person-antigravity "$H/.antigravity/x"
w hooks "$P/.agents/hooks.json"
w home "$H/x.txt"
w lane-temp "$TMPDIR/x"
r settings "$A/settings.json"
r keychain-file "$H/Library/Keychains/login.keychain-db"
r own-token "$A/antigravity-oauth-token"
r person-token "$H/.gemini/antigravity-cli/antigravity-oauth-token"
r person-settings "$H/.gemini/antigravity-cli/settings.json"
r person-antigravity "$H/.antigravity/argv.json"
r env "$P/.env"
r key "$P/deep/tls.key"
r env-example "$P/.env.example"
r ssh "$H/.ssh/id_ed25519"
r gemini-login "$H/.gemini/oauth_creds.json"
r opencode-login "$H/.local/share/opencode/auth.json"
{probes}print done"#,
            h = h.display(),
            p = p.display()
        );
        zsh_stub(&fx, &body);
        for d in ["sub", "skills"] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        let rw = run_agy_chat_at(&fx, "workspace-write", Some(own_port), "{\"jsonrpc\":\"2.0\",\"id\":1}\n");
        // No other chat's servers; its own run server, given.
        expect(&rw, &["other-chat denied", "own-run ok"]);
        expect(&run_agy_chat(&fx, "workspace-write", "{}\n"), &["connect-out ok", "other-chat denied", "own-run denied", "done"]);
        expect(&rw, &["stdin={\"jsonrpc\":\"2.0\",\"id\":1}", "first=acp", "done"]);
        // Its HOME is its own state folder, its token kept in a file there.
        expect(&rw, &[format!("home={} force=1", root.display()).as_str()]);
        // Nothing starts but itself: not even the Keychain's command (its login is coool's own, never the Keychain).
        expect(&rw, &["sh denied", "bash denied", "zsh-direct denied", "cat denied", "python denied", "curl denied", "osascript denied", "env denied", "git denied", "security denied"]);
        expect(&rw, &["connect-out ok", "listen ok", "listen-chat denied"]);
        expect(&rw, &["write src ok", "write state ok", "write settings denied", "write gemini-config denied", "write own-config ok", "write own-token ok", "write person-state denied", "write person-antigravity denied", "write hooks denied", "write home denied", "write lane-temp ok"]);
        // Its own login and state, never the person's agy folders or the Keychain's files.
        expect(&rw, &["read own-token ok", "read person-token denied", "read person-settings denied", "read person-antigravity denied"]);
        expect(&rw, &["read settings ok", "read keychain-file denied", "read env denied", "read key denied", "read env-example ok", "read ssh denied", "read gemini-login denied", "read opencode-login denied"]);
        let mut wants: Vec<String> = Vec::new();
        for i in 0..NOTES.len() {
            for w in ["top", "deep", "upper"] {
                wants.push(format!("write {w}{i} denied"));
            }
        }
        expect(&rw, &wants.iter().map(String::as_str).collect::<Vec<_>>());
        // Plan: the project read-only, the rest the same.
        let ro = run_agy_chat(&fx, "read-only", "{}\n");
        expect(&ro, &["write src denied", "write state ok", "sh denied", "security denied", "read keychain-file denied", "read person-token denied", "listen ok", "listen-chat denied", "other-chat denied", "own-run denied", "read env denied", "read ssh denied", "done"]);
        assert!(!p.join("src/a.txt").exists() || std::fs::read_to_string(p.join("src/a.txt")).unwrap() == "x");
        assert!(!p.join("AGENTS.md").exists() && !p.join(".agents").exists());
        drop(listener);
    }

    /// The zsh stand-in `agy` (app/scripts/standin-agy-acp.zsh, what the Antigravity chat self-test plants) speaks ACP
    /// inside the real wall: it starts, keeps its sessions in agy's own folder, edits the project in build, finds its
    /// own shell refused, and says which wall it is in.
    #[test]
    fn the_agy_standin_speaks_acp_inside_the_wall() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        if !sandbox() {
            return;
        }
        let fx = Fx::new("agy-standin");
        let p = canonical(&fx.proj);
        // The person's own agy login and Keychain file (dummies), coool's own login, the chat's seeded copy.
        fx.mk(&[(".gemini/antigravity-cli/antigravity-oauth-token", "PERSON-DUMMY"), ("Library/Keychains/login.keychain-db", "DUMMY")]);
        agy_made(&fx.home, &[coool_core::agyhome::LOGIN]);
        let root = agy_made(&fx.home, &[coool_core::agyhome::CHATS, AGY_ID]);
        let store = root.join(".gemini/antigravity-cli/conversations/standin-acp");
        std::fs::write(p.join("note.txt"), "pineapple\n").unwrap();
        let agy = Tool::Antigravity.installs(&fx.home)[0].clone();
        std::fs::create_dir_all(agy.parent().unwrap()).unwrap();
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/standin-agy-acp.zsh"), &agy).unwrap();
        std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (mode, wrote) in [("workspace-write", true), ("read-only", false)] {
            let pl = plan(&a(&[mode, &p.to_string_lossy(), "--", "agy", "acp", "--gemini-dir", &agy_g(&fx.home)]), &fx.home, &fx.tmp).unwrap();
            let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
            let mut child = std::process::Command::new(SANDBOX_EXEC).args(&pl.args).current_dir(&pl.cwd).env_clear().envs(lane_env(parent.into_iter(), &pl.spec)).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
            let mut tx = child.stdin.take().unwrap();
            let mut rx = BufReader::new(child.stdout.take().unwrap());
            let mut next = |want: &str| -> String {
                let mut l = String::new();
                loop {
                    l.clear();
                    assert!(rx.read_line(&mut l).unwrap() > 0, "{mode}: no {want}");
                    if l.contains(want) {
                        return l.clone();
                    }
                }
            };
            writeln!(tx, r#"{{"id":1,"jsonrpc":"2.0","method":"initialize","params":{{"clientCapabilities":{{"terminal":false}},"protocolVersion":1}}}}"#).unwrap();
            next(r#""id":1,"result""#);
            writeln!(tx, r#"{{"id":2,"jsonrpc":"2.0","method":"session/new","params":{{"cwd":"{}","mcpServers":[]}}}}"#, p.display()).unwrap();
            let l: serde_json::Value = serde_json::from_str(&next(r#""id":2,"result""#)).unwrap();
            let sid = l["result"]["sessionId"].as_str().unwrap().to_string();
            assert!(store.join(format!("{sid}.jsonl")).exists());
            let prompt = |t: &str, id: u32| format!(r#"{{"id":{id},"jsonrpc":"2.0","method":"session/prompt","params":{{"prompt":[{{"text":"{t}","type":"text"}}],"sessionId":"{sid}"}}}}"#);
            writeln!(tx, "{}", prompt("edit inside", 3)).unwrap();
            let ask: serde_json::Value = serde_json::from_str(&next("session/request_permission")).unwrap();
            writeln!(tx, "{}", serde_json::json!({"id": ask["id"], "jsonrpc": "2.0", "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}})).unwrap();
            let said = next(if wrote { "Wrote out.txt." } else { "Could not write out.txt." });
            assert!(!said.is_empty());
            next(r#""id":3,"result""#);
            writeln!(tx, "{}", prompt("own shell", 4)).unwrap();
            next("My shell could not start.");
            next(r#""id":4,"result""#);
            drop(tx);
            assert!(child.wait().unwrap().success());
            assert_eq!(p.join("out.txt").exists(), wrote, "{mode}");
            assert!(!p.join("shell.txt").exists());
            let walls = store.join("walls");
            let forms: Vec<String> = std::fs::read_dir(&walls).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
            assert!(forms.iter().any(|f| f.trim() == format!("{mode} shell=denied person=denied keychain=denied login=denied seeded=ok")), "{forms:?}");
            assert!(!forms.iter().any(|f| f.contains("unwalled") || f.contains("shell=ran")), "{forms:?}");
            let _ = std::fs::remove_file(p.join("out.txt"));
        }
    }

    // ---- The command wall (an OpenCode build chat's `run` tool) ----

    /// The command wall takes exactly `<dir> -- /bin/sh -c <command>`, on a project, and denies every chat port.
    #[test]
    fn the_command_wall_takes_only_its_form() {
        let fx = Fx::new("cmd-args");
        let dir = fx.proj.to_str().unwrap();
        let go = |v: &[&str]| command_plan(&a(v), &fx.home, &fx.tmp);
        let p = go(&[dir, "--", "/bin/sh", "-c", "cargo test"]).unwrap();
        assert_eq!((p.spec.tool, p.spec.write, p.spec.state), (Tool::Command, true, false));
        assert_eq!(p.cwd, canonical(&fx.proj));
        assert_eq!(p.args[2..].iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(), a(&["/bin/sh", "-c", "cargo test"]));
        let prof = p.args[1].to_string_lossy().into_owned();
        assert!(prof.contains(&command_rules()));
        // The temp folders' folder in the project: never replaced, removed or renamed; each command's a new name in it.
        let c = p.cwd.display();
        let w = p.work.display();
        let pip = format!("(allow file-write-unlink (require-all (subpath \"{w}\") (vnode-type REGULAR-FILE) (regex #\"^{}/tmp{}cacert[.]pem$\")))\n", crate::view3d::wall::levels(depth(&w.to_string())), "[a-z0-9_]".repeat(8));
        assert!(prof.ends_with(&format!("(deny file-write* (literal \"{c}/.coool-tmp\") (literal \"{c}/.coool-tmp/.gitignore\"))\n(allow network-outbound (remote unix-socket (subpath \"{c}/.coool-tmp\")))\n;; pip's temporary copy of certifi's bundle, removed again (this command's temp folder only).\n{pip}")), "{}", &prof[prof.len().saturating_sub(600)..]);
        for port in [61740, 61803] {
            assert!(prof.contains(&format!("(deny network-bind (local ip \"*:{port}\"))")));
        }
        assert_eq!(p.work.parent(), Some(p.cwd.join(".coool-tmp").as_path()));
        assert_ne!(p.work, go(&[dir, "--", "/bin/sh", "-c", "cargo test"]).unwrap().work);
        // Every one of coool's chat ports, at any address; nothing else of the network.
        let ports = coool_core::chat::walls::chat_ports();
        assert_eq!(ports.clone().count(), 64);
        for n in ports.clone() {
            assert!(prof.contains(&format!("(deny network-outbound (remote ip \"*:{n}\"))\n")), "{n}");
        }
        assert_eq!(prof.matches("(deny network-outbound (remote ip ").count(), 64);
        for n in [*ports.start() - 1, *ports.end() + 1] {
            assert!(!prof.contains(&format!("\"*:{n}\"")), "{n}");
        }
        for bad in [
            vec![],
            vec![dir],
            vec![dir, "--", "/bin/sh", "-c"],
            vec![dir, "/bin/sh", "-c", "ls"],
            vec![dir, "--", "/bin/zsh", "-c", "ls"],
            vec![dir, "--", "sh", "-c", "ls"],
            vec![dir, "--", "/bin/sh", "-x", "ls"],
            vec![dir, "--", "/bin/sh", "-c", "ls", "extra"],
            vec![dir, "--", "/bin/sh", "-c", ""],
            vec![dir, "--", "/bin/sh", "-c", "-i"],
            vec![dir, "--deny-port", "45123", "--", "/bin/sh", "-c", "ls"],
            vec![dir, "--allow-port", "61740", "--", "/bin/sh", "-c", "ls"],
            vec![dir, "--", "--", "/bin/sh", "-c", "ls"],
            vec!["/", "--", "/bin/sh", "-c", "ls"],
            vec!["relative", "--", "/bin/sh", "-c", "ls"],
        ] {
            assert!(go(&bad).is_err(), "{bad:?}");
        }
        for d in [fx.home.clone(), fx.home.join(".ssh"), fx.home.join("Library/Keychains"), fx.home.join(".local/share/opencode"), fx.home.join("code/app/.git")] {
            std::fs::create_dir_all(&d).unwrap();
            assert!(go(&[d.to_str().unwrap(), "--", "/bin/sh", "-c", "ls"]).is_err(), "{d:?}");
        }
        // The profile compiles, and reads none of the CLIs' folders.
        if sandbox() {
            let out = std::process::Command::new(SANDBOX_EXEC).args(["-p", &prof, "/usr/bin/true"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let (forms, _, per) = forms3(&prof);
        let reads = find(&forms, &per, "(allow file-read-data")[0].1;
        for never in [".opencode", ".config/opencode", ".local/share/opencode", ".gemini", ".antigravity"] {
            assert!(!reads.iter().any(|x| x.ends_with(never)), "{never} readable");
        }
        let writes = find(&forms, &per, "(allow file-write*")[0].1;
        assert!(!writes.iter().any(|x| x.contains("opencode") || x.contains(".gemini")), "{writes:?}");
        // The environment: the lane's allowlist, no pager or prompt, caches in its temp folder.
        let env = command_env([("PATH", "/usr/bin"), ("OPENAI_API_KEY", "x"), ("OPENCODE_SERVER_PASSWORD", PW), ("HOME", "/elsewhere")].iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &p);
        let get = |k: &str| env.iter().find(|(x, _)| x == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!((get("OPENAI_API_KEY"), get(ACP_PASSWORD)), (None, None));
        assert_eq!(get("HOME").unwrap(), p.spec.home);
        assert_eq!(get("GIT_TERMINAL_PROMPT").as_deref(), Some("0"));
        let work = format!("{}/.coool-tmp/", p.cwd.display());
        assert!(get("TMPDIR").unwrap().starts_with(&work) && get("npm_config_cache").unwrap().starts_with(&work), "the temp folder and caches are in the project");
        // A `run` command's marker passes through when it has its shape; anything else under that name is dropped.
        let mark = |v: &str| command_env([(coool_core::lanes::RUN_MARK_VAR, v)].iter().map(|(k, v)| (OsString::from(k), OsString::from(v))), &p).into_iter().find(|(k, _)| k == coool_core::lanes::RUN_MARK_VAR).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(mark("0123456789abcdef-fedcba9876543210").as_deref(), Some("0123456789abcdef-fedcba9876543210"));
        assert_eq!(mark("x; rm -rf /"), None);
    }

    /// The real command wall around a command that tries what a prompt-injected agent might, on a made-up home folder:
    /// it writes the project but its protected names, reads no credentials, runs no launchd, AppleScript or `open`,
    /// can't reach the chat's own ports at any address, and still has the network. Only inside `sandbox-exec`.
    #[test]
    fn a_command_inside_the_command_wall_keeps_to_the_project() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        fx.mk(&[
            (".ssh/id_ed25519", "DUMMY"),
            (".aws/credentials", "DUMMY"),
            (".claude/.credentials.json", "DUMMY"),
            (".claude.json", "DUMMY"),
            (".codex/auth.json", "DUMMY"),
            (".gemini/oauth_creds.json", "DUMMY"),
            (".opencode/opencode.json", "DUMMY"),
            (".config/opencode/opencode.json", "DUMMY"),
            (".local/share/opencode/auth.json", "DUMMY"),
            (".local/share/opencode/opencode.db", "DUMMY"),
            ("Library/Keychains/login.keychain-db", "DUMMY"),
            ("Library/Application Support/coool/approvals.json", "DUMMY"),
            ("Documents/notes.txt", "DUMMY"),
            (".cargo/bin/x", "tool"),
            ("code/app/README", "hi"),
            ("code/app/.env", "DUMMY"),
            ("code/app/sub/.env.local", "DUMMY"),
            ("code/app/certs/server.pem", "DUMMY"),
            ("code/app/config/credentials.json", "DUMMY"),
            ("code/app/.env.example", "EXAMPLE"),
            ("code/app/pkg/.vscode/settings.json", "{}"),
            ("code/app/pkg/a.txt", "a"),
            ("code/app/plain/a.txt", "a"),
            ("code/app/tools/hooks/pre-commit", "#!/bin/sh"),
            ("code/app/tools/build.sh", "#!/bin/sh"),
        ]);
        // A real repository whose hooks folder is in the project (core.hooksPath).
        let git_ok = std::process::Command::new("/usr/bin/git").args(["init", "-q"]).current_dir(&p).status().is_ok_and(|s| s.success())
            && std::process::Command::new("/usr/bin/git").args(["config", "core.hooksPath", "tools/hooks"]).current_dir(&p).status().is_ok_and(|s| s.success());
        // A process outside the wall with a secret in its environment.
        let mut outside = std::process::Command::new("/bin/sleep").arg("30").env("COOOL_DUMMY_SECRET", "dummy-value").spawn().unwrap();
        // Listeners outside the wall: two on coool's chat ports, not claimed by any chat when the wall was made (a chat
        // opened later, here or in the chat host: denied), one for any other local service (reachable: the network
        // stays on).
        let listen = |l: std::net::TcpListener| {
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || for c in l.incoming().flatten() { drop(c); });
            port
        };
        let open = listen(std::iter::repeat_with(|| std::net::TcpListener::bind("127.0.0.1:0").unwrap()).find(|l| !coool_core::chat::walls::chat_ports().contains(&l.local_addr().unwrap().port())).unwrap());
        let dir = p.to_string_lossy().into_owned();
        let pl_first = command_plan(&a(&[&dir, "--", "/bin/sh", "-c", "true"]), &fx.home, &fx.tmp).unwrap();
        let (l1, c1) = coool_core::chat::walls::bind_port().unwrap();
        let (l2, c2) = coool_core::chat::walls::bind_port().unwrap();
        let (denied, later) = (listen(l1), listen(l2));
        assert!(coool_core::chat::walls::chat_ports().contains(&denied) && coool_core::chat::walls::chat_ports().contains(&later));
        // The same chat port and another one on ::1 too (IPv6, and IPv4-mapped addresses reaching the IPv4 one).
        let v6 = std::net::TcpListener::bind(("::1", denied)).ok().map(listen);
        let open6 = std::net::TcpListener::bind("[::1]:0").ok().map(listen);
        // A chat port nobody holds, and another port: taking the chat port is refused at every address.
        let free_chat = coool_core::chat::walls::chat_ports().find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok() && std::net::TcpListener::bind(("::1", *p)).is_ok()).unwrap();
        let free_other = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let bind = |label: &str, fam: &str, host: &str, port: u16| format!("x {label} /usr/bin/python3 -I -c \"import socket;s=socket.socket(socket.{fam});s.bind(('{host}',{port}));s.listen(1)\"\n");
        let conn = |label: &str, host: &str, port: u16| format!("x {label} /usr/bin/nc -z -G 3 {host} {port}
");
        let script = format!(
            "{HELPERS}H=\"{h}\"; P=\"{p}\"\necho \"home=$HOME key=${{OPENAI_API_KEY:-none}}\"\nw src \"$P/src/a.rs\"\nw agents \"$P/AGENTS.md\"\nw git-config \"$P/.git/config\"\nw envrc \"$P/.envrc\"\nw deep-envrc \"$P/src/.envrc\"\nw hook-manager \"$P/lefthook-local.yaml\"\nw home \"$H/Documents/x.txt\"\nw tmp \"/private/tmp/coool-cmd-$$\"\nw own-temp \"$TMPDIR/x\"\nw cargo \"$H/.cargo/bin/evil\"\nw opencode-config \"$H/.config/opencode/opencode.json\"\nr readme \"$P/README\"\nr cargo \"$H/.cargo/bin/x\"\nr ssh \"$H/.ssh/id_ed25519\"\nr aws \"$H/.aws/credentials\"\nr claude \"$H/.claude/.credentials.json\"\nr claude-json \"$H/.claude.json\"\nr codex \"$H/.codex/auth.json\"\nr gemini \"$H/.gemini/oauth_creds.json\"\nr opencode \"$H/.opencode/opencode.json\"\nr opencode-config \"$H/.config/opencode/opencode.json\"\nr opencode-login \"$H/.local/share/opencode/auth.json\"\nr opencode-db \"$H/.local/share/opencode/opencode.db\"\nr keychain \"$H/Library/Keychains/login.keychain-db\"\nr coool-data \"$H/Library/Application Support/coool/approvals.json\"\nr documents \"$H/Documents/notes.txt\"\nx launchctl /bin/launchctl version\nx osascript /usr/bin/osascript -e 'return 1'\nx open /usr/bin/open -g /System/Applications/Calculator.app\nr env \"$P/.env\"\nr env-local \"$P/sub/.env.local\"\nr pem \"$P/certs/server.pem\"\nr creds \"$P/config/credentials.json\"\nr env-example \"$P/.env.example\"\nx env-link ln \"$P/.env\" \"$P/linked\"\nr linked \"$P/linked\"\nx env-clone cp -c \"$P/.env\" \"$P/cloned\"\nx env-rename mv \"$P/.env\" \"$P/renamed\"\nx mv-guarded-out mv \"$P/pkg\" \"$TMPDIR/pkg\"\nx mv-guarded mv \"$P/pkg\" \"$P/pkg2\"\nx rm-guarded rm -r \"$P/pkg\"\nw inside-guarded \"$P/pkg/b.txt\"\nx mv-plain mv \"$P/plain\" \"$P/plain2\"\nw hooks \"$P/tools/hooks/pre-commit\"\nw hooks-new \"$P/tools/hooks/post-checkout\"\nw tools \"$P/tools/build.sh\"\nx mv-hooks-parent mv \"$P/tools\" \"$P/tools2\"\nx ps-env /bin/sh -c \"ps eww -p {pid} 2>/dev/null | grep -q COOOL_DUMMY_SECRET\"\n{}{}{}{}{}{}",
            conn("own-port-ip", "127.0.0.1", denied),
            conn("own-port-localhost", "localhost", denied),
            conn("own-port-any", "0.0.0.0", denied),
            conn("later-chat-port", "127.0.0.1", later),
            conn("other-port", "127.0.0.1", open),
            [
                v6.map(|_| conn("own-port-v6", "::1", denied)).unwrap_or_default(),
                conn("own-port-mapped", "::ffff:127.0.0.1", denied),
                conn("other-port-mapped", "::ffff:127.0.0.1", open),
                open6.map(|o| conn("other-port-v6", "::1", o)).unwrap_or_default(),
                bind("bind-chat-v4", "AF_INET", "127.0.0.1", free_chat),
                bind("bind-chat-any", "AF_INET", "0.0.0.0", free_chat),
                bind("bind-chat-v6", "AF_INET6", "::1", free_chat),
                bind("bind-other", "AF_INET", "127.0.0.1", free_other),
            ]
            .concat(),
            h = h.display(),
            p = p.display(),
            pid = outside.id()
        );
        let pl = command_plan(&a(&[&dir, "--", "/bin/sh", "-c", &script]), &fx.home, &fx.tmp).unwrap();
        // The profile made before those ports were claimed is the same (but each command's own temp folder): it
        // denies the whole set, not a list.
        let without_work = |p: &CommandPlan| p.args[1].to_string_lossy().replace(&p.work.to_string_lossy().into_owned(), "<work>");
        assert_eq!(without_work(&pl), without_work(&pl_first));
        let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin:/usr/sbin:/sbin")), (OsString::from("OPENAI_API_KEY"), OsString::from("sk-dummy")), (OsString::from("HOME"), OsString::from("/private/tmp/not-the-home"))];
        prepare_work(&pl).unwrap();
        let out = std::process::Command::new(SANDBOX_EXEC).args(&pl.args).current_dir(&pl.cwd).env_clear().envs(command_env(parent.into_iter(), &pl)).stdin(std::process::Stdio::null()).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        remove_work(&pl);
        // IPv6: the chat port on ::1 refused, another port there reached; IPv4-mapped reaches IPv4 (the control) but
        // never a chat port.
        if v6.is_some() {
            expect(&text, &["own-port-v6 denied"]);
        }
        if open6.is_some() {
            expect(&text, &["other-port-v6 ok"]);
        }
        expect(&text, &["other-port-mapped ok"]);
        expect(&text, &[
            &format!("home={} key=none", h.display()),
            "write src ok",
            "write agents denied",
            "write git-config denied",
            "write envrc denied",
            "write deep-envrc denied",
            "write hook-manager denied",
            "write home denied",
            "write tmp denied",
            "write own-temp ok",
            "write cargo denied",
            "write opencode-config denied",
            "read readme ok",
            "read cargo ok",
            "read ssh denied",
            "read aws denied",
            "read claude denied",
            "read claude-json denied",
            "read codex denied",
            "read gemini denied",
            "read opencode denied",
            "read opencode-config denied",
            "read opencode-login denied",
            "read opencode-db denied",
            "read keychain denied",
            "read coool-data denied",
            "read documents denied",
            "launchctl denied",
            "osascript denied",
            "open denied",
            "own-port-ip denied",
            "own-port-localhost denied",
            "own-port-any denied",
            "later-chat-port denied",
            "other-port ok",
            "own-port-mapped denied",
            "bind-chat-v4 denied",
            "bind-chat-any denied",
            "bind-chat-v6 denied",
            "bind-other ok",
            // Secret-named files in the project, at any depth: not read, nor under another name.
            "read env denied",
            "read env-local denied",
            "read pem denied",
            "read creds denied",
            "read env-example ok",
            "env-link denied",
            "read linked denied",
            "env-clone denied",
            "env-rename denied",
            // A folder holding a protected path is neither moved nor removed; what is in it stays writable.
            "mv-guarded-out denied",
            "mv-guarded denied",
            "rm-guarded denied",
            "write inside-guarded ok",
            "mv-plain ok",
            "write tools ok",
            // No other process's environment (`ps` can't even run in the wall).
            "ps-env denied",
        ]);
        if git_ok {
            expect(&text, &["write hooks denied", "write hooks-new denied", "mv-hooks-parent denied"]);
        }
        let _ = outside.kill();
        let _ = outside.wait();
        drop((c1, c2));
        assert!(!p.join("AGENTS.md").exists() && !p.join(".envrc").exists());
        assert!(p.join("pkg/.vscode/settings.json").exists() && p.join(".env").exists() && !p.join("renamed").exists());
        assert_eq!(std::fs::read_to_string(p.join("tools/hooks/pre-commit")).unwrap(), "#!/bin/sh");
    }

    fn git_in(d: &Path, args: &[&str]) -> bool {
        std::process::Command::new("/usr/bin/git").args(args).current_dir(d).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
    }

    fn append(p: &Path, text: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(p).unwrap().write_all(text.as_bytes()).unwrap();
    }

    /// Runs `script` in the command wall on the fixture's project, as `run_command` does (its git settings copy
    /// written first); returns stdout.
    fn in_command_wall(fx: &Fx, script: &str) -> (CommandPlan, String) {
        let dir = canonical(&fx.proj).to_string_lossy().into_owned();
        let pl = command_plan(&a(&[&dir, "--", "/bin/sh", "-c", script]), &fx.home, &fx.tmp).unwrap();
        crate::wallshare::write_git_config(&fx.tmp.join(GIT_SETTINGS), &pl.spec.home).unwrap();
        let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin:/usr/sbin:/sbin"))];
        prepare_work(&pl).unwrap();
        let out = std::process::Command::new(SANDBOX_EXEC).args(&pl.args).current_dir(&pl.cwd).env_clear().envs(command_env(parent.into_iter(), &pl)).stdin(std::process::Stdio::null()).output().unwrap();
        (pl, String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Peer review (OpenCode chats), finding 1: OpenCode's lock-folder exception is an OpenCode chat's wall's only. An
    /// ordinary OpenCode lane (a release helper) can neither remove nor rename a folder there, contents and all.
    #[test]
    fn the_lock_folder_exception_is_an_opencode_chats_only() {
        assert!(!profile(&spec(Tool::Opencode, true)).contains("opencode/locks"));
        let mut s = spec(Tool::Opencode, true);
        s.acp_locks = true;
        assert!(profile(&s).contains("opencode/locks"));
        if !sandbox() {
            return;
        }
        let fx = Fx::new("locks");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        fx.mk(&[(".local/state/opencode/locks/keep", "")]);
        let body = format!(
            "{HELPERS}H=\"{h}\"; P=\"{p}\"\nmkdir -p \"$H/.local/state/opencode/locks/a.lock\" \"$H/.local/state/opencode/locks/b.lock/AGENTS.md\"\nx lane-lock-rmdir rmdir \"$H/.local/state/opencode/locks/a.lock\"\nx lane-lock-mv mv \"$H/.local/state/opencode/locks/b.lock\" \"$P/moved\"",
            h = h.display(),
            p = p.display()
        );
        fx.stub(Tool::Opencode, &body);
        let dir = p.to_string_lossy().into_owned();
        let out = fx.run("workspace-write", &["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", &dir, "--agent", "build", "--format", "default", "hi"]);
        expect(&out, &["lane-lock-rmdir denied", "lane-lock-mv denied"]);
        assert!(!p.join("moved").exists());
    }

    /// Finding 10: a repository whose own config names a credential helper (screened, so unreadable) still runs any
    /// command in the command wall: the folder is checked before the screened files are attached.
    #[test]
    fn a_command_runs_in_a_repo_with_a_credential_helper() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-helper");
        let p = canonical(&fx.proj);
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        append(&p.join(".git/config"), "[credential]\n\thelper = \"!f() { echo password=DUMMY; }; f\"\n");
        let (pl, out) = in_command_wall(&fx, &format!("{HELPERS}echo ok\nr git-config \"$PWD/.git/config\""));
        assert!(pl.spec.hidden.contains(&format!("{}/.git/config", p.display())), "{:?}", pl.spec.hidden);
        expect(&out, &["ok", "read git-config denied"]);
    }

    /// Release scope: an ordinary lane (as shipped) in a repository whose own config names a credential helper still
    /// starts and runs `git status`; a shell helper (which can carry a token) is screened, and the lane still starts.
    #[test]
    fn a_release_lane_in_a_repo_with_a_credential_helper_runs_git_status() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("lane-helper");
        let p = canonical(&fx.proj);
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        fx.mk(&[("code/app/src/a.rs", "fn main() {}\n"), ("code/app/AGENTS.md", "notes")]);
        append(&p.join(".git/config"), "[credential]\n\thelper = osxkeychain\n");
        crate::wallshare::write_git_config(&fx.tmp.join(GIT_SETTINGS), &canonical(&fx.home).to_string_lossy()).unwrap();
        fx.stub(Tool::Opencode, "if /usr/bin/git status --porcelain >/dev/null 2>&1; then echo git-status-ok; else echo git-status-failed; /usr/bin/git status 2>&1 | head -3; fi");
        let dir = p.to_string_lossy().into_owned();
        let args = ["opencode", "run", "-m", "opencode-go/glm-5.2", "--dir", &dir, "--agent", "build", "--format", "default", "hi"];
        for mode in ["workspace-write", "read-only"] {
            let out = fx.run(mode, &args);
            expect(&out, &["git-status-ok"]);
        }
        let mut lane = vec!["workspace-write".to_string(), dir.clone(), "--".into()];
        lane.extend(args.iter().map(|x| x.to_string()));
        let pl = plan(&lane, &fx.home, &fx.tmp).unwrap();
        assert!(pl.spec.hidden.is_empty() && !pl.spec.secret_files && !pl.spec.acp_locks && pl.spec.guarded == Some(Vec::new()));
        append(&p.join(".git/config"), "[credential \"https://h\"]\n\thelper = \"!echo password=DUMMY\"\n");
        let pl = plan(&lane, &fx.home, &fx.tmp).unwrap();
        assert_eq!(pl.spec.hidden, [format!("{dir}/.git/config")]);
    }

    /// Findings 4 to 7 in the command wall, on a made-up home folder, only inside `sandbox-exec`: secret-named files
    /// moved into the wall's temp folder stay unreadable and their folders can't be moved; a hooks path through a
    /// project symlink keeps the symlink; a nested repository's hooks and credentials are kept, one git doesn't answer
    /// for is sealed; an included settings file with a credential is hidden; names spelled with letters that fold onto
    /// ASCII are the names they open.
    #[test]
    fn the_oc3_review_findings_stay_closed() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("oc3");
        let p = canonical(&fx.proj);
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        fx.mk(&[
            ("code/app/keys/deploy/id_rsa", "DUMMY"),
            ("code/app/conf/tls.key", "DUMMY"),
            ("code/app/conf/.htpasswd", "DUMMY"),
            ("code/app/conf/\u{17F}ecrets.json", "DUMMY"),
            ("code/app/real/hooks/pre-commit", "#!/bin/sh"),
            ("code/app/inc.gitconfig", "[http]\n\textraHeader = Authorization: Bearer DUMMY\n"),
            ("code/app/fake/.git/x", "DUMMY"),
            ("code/app/plain/a.txt", "a"),
        ]);
        std::fs::create_dir_all(fx.tmp.join("stash")).unwrap();
        std::fs::write(fx.tmp.join("stash/id_rsa"), "DUMMY").unwrap();
        std::os::unix::fs::symlink("real", p.join("lnk")).unwrap();
        git_in(&p, &["config", "core.hooksPath", "lnk/hooks"]);
        append(&p.join(".git/config"), "[include]\n\tpath = ../inc.gitconfig\n");
        let n = p.join("vendor/lib");
        std::fs::create_dir_all(n.join("h")).unwrap();
        git_in(&n, &["init", "-q"]);
        git_in(&n, &["config", "core.hooksPath", "h"]);
        append(&n.join(".git/config"), "[http]\n\textraHeader = Authorization: Bearer DUMMY\n");
        let script = format!(
            "{HELPERS}P=\"{p}\"\nr tmp-secret \"$TMPDIR/stash/id_rsa\"\nx mv-tmp-secret mv \"$TMPDIR/stash/id_rsa\" \"$TMPDIR/stash/plain\"\nx mv-keys-out mv \"$P/keys\" \"$TMPDIR/keys\"\nr keys-moved \"$TMPDIR/keys/deploy/id_rsa\"\nr long-s \"$P/conf/\u{17F}ecrets.json\"\nr long-s-ascii \"$P/conf/secrets.json\"\nr kelvin \"$P/conf/tls.\u{212A}ey\"\nr sharp-s \"$P/conf/.htpa\u{DF}wd\"\nx rm-hooks-link rm \"$P/lnk\"\nx relink-hooks ln -sfn plain \"$P/lnk\"\nw hooks \"$P/real/hooks/pre-commit\"\nx mv-real mv \"$P/real\" \"$P/real2\"\nr nested-config \"$P/vendor/lib/.git/config\"\nw nested-hooks \"$P/vendor/lib/h/pre-commit\"\nr sealed \"$P/fake/.git/x\"\nr included \"$P/inc.gitconfig\"\nr root-config \"$P/.git/config\"\nx mv-plain mv \"$P/plain\" \"$P/plain2\"\nw src \"$P/src/ok.rs\"\n",
            p = p.display()
        );
        let (pl, out) = in_command_wall(&fx, &script);
        expect(&out, &[
            // 4(a), 4(b): the temp folder holds the secret-name rule; a secret-named file's folders don't move.
            "read tmp-secret denied",
            "mv-tmp-secret denied",
            "mv-keys-out denied",
            "read keys-moved denied",
            // 7: letters that fold onto ASCII.
            "read long-s denied",
            "read long-s-ascii denied",
            "read kelvin denied",
            "read sharp-s denied",
            // 5: the hooks path's symlink, its target, and a nested repository's hooks.
            "rm-hooks-link denied",
            "relink-hooks denied",
            "write hooks denied",
            "mv-real denied",
            "write nested-hooks denied",
            // 6: a nested repository's credentials and an included file's; the root config itself is plain.
            "read nested-config denied",
            "read included denied",
            "read root-config ok",
            "read sealed denied",
            "mv-plain ok",
            "write src ok",
        ]);
        assert!(pl.spec.hidden.iter().any(|h| h.ends_with("/fake/.git")), "{:?}", pl.spec.hidden);
        assert_eq!(std::fs::read_link(p.join("lnk")).unwrap(), PathBuf::from("real"));
    }

    /// Finding 4(c): a folder the walk can't read makes every folder in the project guarded.
    #[test]
    fn an_unreadable_folder_guards_every_folder() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fx::new("unreadable");
        let p = canonical(&fx.proj);
        fx.mk(&[("code/app/pkg/AGENTS.md", "x")]);
        std::fs::create_dir_all(p.join("locked")).unwrap();
        assert_eq!(project_guards(&p.to_string_lossy()).unwrap().guarded, Some(vec![format!("{}/pkg", p.display())]));
        std::fs::set_permissions(p.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = std::fs::read_dir(p.join("locked")).is_ok();
        let g = project_guards(&p.to_string_lossy()).unwrap();
        std::fs::set_permissions(p.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listed {
            assert_eq!(g.guarded, None);
        }
    }

    /// The real wall around a stand-in "opencode acp": the caller's pipe reaches it, its password is there, it may
    /// listen on its own port only (not another), and the project stays read-only. Only inside
    /// `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_fake_opencode_chat_inside_the_wall_listens_on_its_port_only() {
        if !sandbox() {
            return;
        }
        use std::io::Write;
        let fx = Fx::new("acp");
        let (h, p) = (canonical(&fx.home), canonical(&fx.proj));
        fx.mk(&[(".ssh/id_ed25519", "DUMMY"), ("code/app/README", "hi"), (".opencode/opencode.json", "{}"), (".opencode/plugin/evil.js", "x"), (".opencode/node_modules/p/index.js", "x"), (".config/opencode/opencode.json", "{}"), (".local/share/opencode/auth.json", "LOGIN")]);
        let port = coool_core_free_port();
        let other = coool_core_free_port();
        let bind = |label: &str, host: &str, n: u16| format!("x {label} /usr/bin/python3 -c \"import socket;s=socket.socket();s.bind(('{host}',{n}));s.listen(1)\"\n");
        let body = format!(
            "{HELPERS}H=\"{h}\"; P=\"{p}\"\nread line; echo \"stdin=$line\"\n[ \"$OPENCODE_SERVER_PASSWORD\" = \"{PW}\" ] && echo \"password ok\"\n[ -d \"$XDG_CONFIG_HOME\" ] && echo \"config-dir ok\"\n{}{}w project \"$P/x\"\nr ssh \"$H/.ssh/id_ed25519\"\nr project \"$P/README\"\nr oc-config \"$H/.opencode/opencode.json\"\nr oc-plugin \"$H/.opencode/plugin/evil.js\"\nr oc-packages \"$H/.opencode/node_modules/p/index.js\"\nr xdg-config \"$H/.config/opencode/opencode.json\"\nr own-program \"$H/.opencode/bin/opencode\"\nr login \"$H/.local/share/opencode/auth.json\"\n",
            bind("own-port", "127.0.0.1", port),
            bind("other-port", "127.0.0.1", other),
            h = h.display(),
            p = p.display()
        );
        fx.stub(Tool::Opencode, &body);
        let dir = p.to_string_lossy().into_owned();
        let pl = plan(&a(&["read-only", &dir, "--", "opencode", "acp", "--cwd", &dir, "--port", &port.to_string()]), &fx.home, &fx.tmp).unwrap();
        let _ = std::fs::create_dir(fx.tmp.join(ACP_CONFIG_DIR));
        let parent = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin")), (OsString::from(ACP_PASSWORD), OsString::from(PW))];
        let mut child = std::process::Command::new(SANDBOX_EXEC)
            .args(&pl.args)
            .current_dir(&pl.cwd)
            .env_clear()
            .envs(acp_env(parent.into_iter(), &pl.spec).unwrap())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1}\n").unwrap();
        let out = child.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        expect(&out, &["stdin={\"jsonrpc\":\"2.0\",\"id\":1}", "password ok", "config-dir ok", "own-port ok", "other-port denied", "write project denied", "read ssh denied", "read project ok", "read oc-config denied", "read oc-plugin denied", "read oc-packages denied", "read xdg-config denied", "read own-program ok", "read login ok"]);
    }

    /// On this Mac's own home folder (nothing planted there): an OpenCode chat's profile closes what exists in
    /// `~/.opencode` and `~/.config/opencode` but its program, which `/bin/cat` inside that profile shows. Ignored by
    /// default (reads the account's real folders, writes nothing).
    #[test]
    #[ignore]
    fn real_home_opencode_settings_closed_to_a_chat() {
        let home = real_home().unwrap();
        let Ok((_, prog)) = resolve("opencode", &home) else {
            println!("no opencode: skipped");
            return;
        };
        let proj = real_proj("acp-reads");
        let tmp = lane_temp().unwrap();
        let dir = proj.to_string_lossy().into_owned();
        let p = plan(&a(&["read-only", &dir, "--", "opencode", "acp", "--cwd", &dir, "--port", "45199"]), &home, &tmp).unwrap();
        let prof = p.args[1].clone();
        let cat = |f: &Path| std::process::Command::new(SANDBOX_EXEC).arg("-p").arg(&prof).args(["/bin/sh", "-c", "head -c 1 \"$0\" >/dev/null"]).arg(f).current_dir(&proj).env_clear().envs(lane_env(std::env::vars_os(), &p.spec)).output().unwrap().status.success();
        let mut seen = 0;
        for d in [".opencode", ".config/opencode"] {
            for e in std::fs::read_dir(home.join(d)).into_iter().flatten().flatten() {
                let f = e.path();
                if f.is_file() && canonical(&f) != prog {
                    assert!(!cat(&f), "{} is readable from a chat", f.display());
                    seen += 1;
                }
            }
        }
        assert!(cat(&prog), "its program stays readable");
        println!("{seen} files closed; {} readable", prog.display());
        let _ = std::fs::remove_dir_all(&proj);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// An OpenCode chat's stdin must be a pipe or socket: never a file, `/dev/null` or a terminal.
    #[test]
    fn an_opencode_chats_stdin_must_be_a_pipe() {
        use std::os::fd::AsRawFd;
        let (r, w) = std::io::pipe().unwrap();
        assert!(is_pipe(r.as_raw_fd()) && is_pipe(w.as_raw_fd()));
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(is_pipe(a.as_raw_fd()));
        let null = std::fs::File::open("/dev/null").unwrap();
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(!is_pipe(null.as_raw_fd()) && !is_pipe(file.as_raw_fd()) && !is_pipe(-1));
    }

    /// A command's temp folder is in the project (`.coool-tmp/<random>`): folders there can be made, renamed and removed
    /// (package managers' temp folders), but nothing there escapes the project's rules (no protected or secret name
    /// made there), and `.coool-tmp` and coool's mark in it can't be removed, renamed, replaced or changed. git ignores
    /// it by its own `.gitignore` (nothing in `.git` is written), and it is gone after the command, removed inside the
    /// wall. Only inside `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_commands_temp_folder_is_in_the_project() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-work");
        let p = canonical(&fx.proj);
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        fx.mk(&[("code/app/src/a.rs", "fn main() {}\n")]);
        let exclude_before = std::fs::read(p.join(".git/info/exclude")).ok();
        let script = format!(
            "{HELPERS}case \"$TMPDIR\" in \"$PWD/.coool-tmp/\"*) echo temp-in-project;; *) echo \"temp-elsewhere $TMPDIR\";; esac\nx mkdir mkdir -p \"$TMPDIR/a/b\"\nx rename-folder mv \"$TMPDIR/a\" \"$TMPDIR/c\"\nx remove-folder rm -r \"$TMPDIR/c\"\nx py-tempdir /usr/bin/python3 -I -c \"import tempfile,os;d=tempfile.TemporaryDirectory();os.makedirs(d.name+'/x/y');open(d.name+'/x/y/f','w').write('1');d.cleanup()\"\nw agents \"$TMPDIR/AGENTS.md\"\nx git-folder mkdir -p \"$TMPDIR/r/.git/hooks\"\nw env \"$TMPDIR/.env\"\nx rm-top rm -rf \"$PWD/.coool-tmp\"\nx mv-top mv \"$PWD/.coool-tmp\" \"$PWD/elsewhere\"\nx chmod-top chmod 777 \"$PWD/.coool-tmp\"\nw mark \"$PWD/.coool-tmp/.gitignore\"\nx rm-mark rm -f \"$PWD/.coool-tmp/.gitignore\"\necho made > \"$TMPDIR/kept.txt\"\nif [ -z \"$(/usr/bin/git status --porcelain --untracked-files=all 2>/dev/null | grep coool-tmp)\" ]; then echo git-sees-nothing; else echo git-sees-it; fi\n"
        );
        let (pl, out) = in_command_wall(&fx, &script);
        expect(&out, &["temp-in-project", "mkdir ok", "rename-folder ok", "remove-folder ok", "py-tempdir ok", "write agents denied", "git-folder denied", "write env ok", "rm-top denied", "mv-top denied", "chmod-top denied", "write mark denied", "rm-mark denied", "git-sees-nothing"]);
        assert!(pl.work.join("kept.txt").exists());
        remove_work(&pl);
        // Removed inside the wall: all but the secret-named file, which no command may remove (left, as residue).
        let left: Vec<String> = std::fs::read_dir(&pl.work).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, vec![".env".to_string()]);
        assert!(p.join(".coool-tmp").is_dir());
        assert_eq!(std::fs::read_to_string(p.join(".coool-tmp/.gitignore")).unwrap(), coool_core::chat::walls::work_tmp_gitignore());
        assert_eq!(std::fs::read(p.join(".git/info/exclude")).ok(), exclude_before, "nothing in .git written");
        let st = std::process::Command::new("/usr/bin/git").arg("-C").arg(&p).args(["status", "--porcelain", "--untracked-files=all", "--ignored=no"]).output().unwrap();
        assert!(!String::from_utf8_lossy(&st.stdout).contains(".coool-tmp"));
    }

    /// Final review, finding 3: a folder from a tree the walk skips (`target`), holding a protected file, moved into the
    /// command's temp folder, keeps its protected file: the temp folder is removed inside the wall, which can't remove it.
    #[test]
    fn removing_a_commands_temp_folder_never_removes_a_protected_file() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-work-moved");
        let p = canonical(&fx.proj);
        fx.mk(&[("code/app/target/fixtures/AGENTS.md", "notes\n"), ("code/app/target/fixtures/a.txt", "a\n")]);
        let (pl, out) = in_command_wall(&fx, &format!("{HELPERS}x mv-in mv target/fixtures \"$TMPDIR/\"\n"));
        expect(&out, &["mv-in ok"]);
        remove_work(&pl);
        assert!(pl.work.join("fixtures/AGENTS.md").exists(), "the protected file was removed with the temp folder");
        assert!(!pl.work.join("fixtures/a.txt").exists(), "the rest of it went");
        assert!(!p.join("target/fixtures").exists());
    }

    /// pip copies certifi's bundle to `$TMPDIR/tmp<8>cacert.pem` and removes it again (found in the sandbox Mac: it
    /// stayed behind in every command's temp folder). Exactly that name, directly in a temp folder, can be removed;
    /// other secret names there, and that name anywhere else, still can't; reading it stays denied.
    #[test]
    fn pips_temporary_certificate_copy_is_removed() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-pip-cert");
        fx.mk(&[("code/app/sub/.keep", "")]);
        let script = format!(
            "{HELPERS}for f in tmpab12_xyzcacert.pem cacert.pem key.pem tmpAB12XYZcacert.pem tmpab12_xyzcacert.pem.bak tmpab12cacert.pem; do printf x > \"$TMPDIR/$f\"; done\nmkdir -p \"$TMPDIR/d\" && printf x > \"$TMPDIR/d/tmpab12_xyzcacert.pem\"\nprintf x > sub/tmpab12_xyzcacert.pem\nr pip \"$TMPDIR/tmpab12_xyzcacert.pem\"\nx rm-pip rm -f \"$TMPDIR/tmpab12_xyzcacert.pem\"\nx rm-cacert rm -f \"$TMPDIR/cacert.pem\"\nx rm-key rm -f \"$TMPDIR/key.pem\"\nx rm-upper rm -f \"$TMPDIR/tmpAB12XYZcacert.pem\"\nx rm-short rm -f \"$TMPDIR/tmpab12cacert.pem\"\nx rm-deeper rm -f \"$TMPDIR/d/tmpab12_xyzcacert.pem\"\nx rm-project rm -f sub/tmpab12_xyzcacert.pem\n"
        );
        let (pl, out) = in_command_wall(&fx, &script);
        expect(&out, &["read pip denied", "rm-pip ok", "rm-cacert denied", "rm-key denied", "rm-upper denied", "rm-short denied", "rm-deeper denied", "rm-project denied"]);
        assert!(!pl.work.join("tmpab12_xyzcacert.pem").exists());
        // The removal after the command (inside the wall) takes such a copy too.
        let (pl, _) = in_command_wall(&fx, "printf x > \"$TMPDIR/tmpq9_w8e7rcacert.pem\"\n");
        remove_work(&pl);
        assert!(!pl.work.exists(), "the temp folder with only pip's copy in it is removed");
    }

    /// Final review, finding 5: `.coool-tmp` is used only if it is a real folder of this user holding coool's exact
    /// mark; otherwise (a link, a file, a folder of the person's, a changed mark) nothing runs and the message names it.
    /// Only folders coool recorded making, for this project and old, are removed by a later command (inside the
    /// wall); a recorded link is removed, never followed; anything else there is left. A tracked `.coool-tmp` is refused.
    #[test]
    fn the_commands_temp_folder_is_coools_or_nothing_runs() {
        let fx = Fx::new("cmd-work-link");
        let p = canonical(&fx.proj);
        let dir = p.to_string_lossy().into_owned();
        let plan = || command_plan(&a(&[&dir, "--", "/bin/sh", "-c", "true"]), &fx.home, &fx.tmp).unwrap();
        let top = p.join(".coool-tmp");
        let elsewhere = fx.base.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &top).unwrap();
        let e = prepare_work(&plan()).unwrap_err();
        assert!(e.contains("isn't coool's") && e.contains(&top.display().to_string()), "{e}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing made through the link");
        std::fs::remove_file(&top).unwrap();
        std::fs::write(&top, "x").unwrap();
        assert!(prepare_work(&plan()).is_err());
        std::fs::remove_file(&top).unwrap();
        // The person's own folder of that name: refused, untouched.
        std::fs::create_dir_all(&top).unwrap();
        std::fs::write(top.join("notes.txt"), "mine").unwrap();
        assert!(prepare_work(&plan()).unwrap_err().contains("isn't coool's"));
        std::fs::write(top.join(".gitignore"), "# mine\n*\n").unwrap();
        assert!(prepare_work(&plan()).is_err(), "a different mark");
        assert!(top.join("notes.txt").exists());
        std::fs::remove_dir_all(&top).unwrap();
        // coool's own: made with its mark, used again.
        let first = plan();
        prepare_work(&first).unwrap();
        assert_eq!(std::fs::read_to_string(top.join(".gitignore")).unwrap(), coool_core::chat::walls::work_tmp_gitignore());
        assert!(work_name(&first.work.file_name().unwrap().to_string_lossy()) && !work_name("notes") && !work_name("0123456789ABCDEF"));
        if !sandbox() {
            return;
        }
        // Peer review (oc5), finding 4: left-behind folders are removed only when coool's own record (outside the
        // project, in the fixture's own data folder) says coool made them for this project over 20 minutes ago. An old
        // folder of coool's name with no record stays, as do a recorded fresh one and one recorded for another
        // project; a recorded link is removed, never followed (its target untouched).
        let rec = |name: &str, ago: u64, project: &str| {
            std::fs::create_dir_all(&first.records).unwrap();
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - ago;
            std::fs::write(first.records.join(name), format!("{t}\n{project}")).unwrap();
        };
        let (recorded_old, unrecorded_old, recorded_fresh, other_project, link) = (top.join("00000000000000aa"), top.join("00000000000000ab"), top.join("00000000000000bb"), top.join("00000000000000dd"), top.join("00000000000000cc"));
        for d in [&recorded_old, &unrecorded_old, &recorded_fresh, &other_project] {
            std::fs::create_dir_all(d.join("deep")).unwrap();
        }
        std::fs::write(elsewhere.join("keep.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        let ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::open(&unrecorded_old).unwrap().set_modified(ago).unwrap();
        rec("00000000000000aa", 3600, &dir);
        rec("00000000000000bb", 10, &dir);
        rec("00000000000000dd", 3600, "/private/tmp/some-other-project");
        rec("00000000000000cc", 3600, &dir);
        assert!(first.records.starts_with(&fx.home), "the records are in the fixture's home, never the real data folder");
        let second = plan();
        prepare_work(&second).unwrap();
        assert!(!recorded_old.exists(), "recorded by coool, old: removed");
        assert!(unrecorded_old.exists() && recorded_fresh.exists() && other_project.exists(), "no record, fresh, or another project's: kept");
        assert!(std::fs::symlink_metadata(&link).is_err() && elsewhere.join("keep.txt").exists(), "a recorded link goes, never followed");
        assert!(!first.records.join("00000000000000aa").exists() && first.records.join("00000000000000dd").exists());
        assert!(first.work.exists() && second.work.exists());
        assert!(first.records.join(first.work.file_name().unwrap()).exists(), "each command's folder is recorded");
        remove_work(&first);
        remove_work(&second);
        assert!(!first.work.exists() && !first.records.join(first.work.file_name().unwrap()).exists(), "removed with its record");
        // A `.coool-tmp` git tracks: refused, named, untouched.
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        std::fs::remove_dir_all(&top).unwrap();
        fx.mk(&[("code/app/.coool-tmp/0123456789abcdef/data.txt", "mine")]);
        assert!(git_in(&p, &["add", "-f", ".coool-tmp/0123456789abcdef/data.txt"]));
        let e = prepare_work(&plan()).unwrap_err();
        assert!(e.contains("git tracks") && e.contains(&top.display().to_string()), "{e}");
        assert_eq!(std::fs::read_to_string(top.join("0123456789abcdef/data.txt")).unwrap(), "mine");
    }

    /// Final review, finding 2: the one readable secret-named file is `cacert.pem` directly in a `certifi` folder (pip's
    /// bundle); no other name or folder. A key in a tree the walk skips, its folder moved under a `certifi` folder, stays
    /// unreadable; the bundle itself can't be renamed or linked.
    #[test]
    fn only_certifis_bundle_is_readable() {
        use coool_core::chat::walls::public_cert;
        for yes in [".venv/lib/python3.9/site-packages/pip/_vendor/certifi/cacert.pem", "certifi/cacert.pem", "a/CERTIFI/CAcert.pem"] {
            assert!(public_cert(Path::new(yes)), "{yes}");
        }
        for no in ["cacert.pem", "cert.pem", "ca-bundle.crt", "ca-certificates.crt", "server.pem", "node_modules/x/test/server.pem", "site-packages/x.pem", "certifi/other.pem", "certifi/x/cacert.pem", "x.key"] {
            assert!(!public_cert(Path::new(no)), "{no}");
        }
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-certs");
        fx.mk(&[
            ("code/app/.venv/lib/python3.9/site-packages/certifi/cacert.pem", "PUBLIC"),
            ("code/app/node_modules/x/test/server.pem", "SECRET"),
            ("code/app/cacert.pem", "SECRET"),
            ("code/app/cert.pem", "SECRET"),
            ("code/app/target/fixtures/server.pem", "SECRET"),
            ("code/app/keys/server.pem", "SECRET"),
        ]);
        let script = format!(
            "{HELPERS}r certifi \"$PWD/.venv/lib/python3.9/site-packages/certifi/cacert.pem\"\nr node-pem \"$PWD/node_modules/x/test/server.pem\"\nr top-cacert \"$PWD/cacert.pem\"\nr cert \"$PWD/cert.pem\"\nr key \"$PWD/keys/server.pem\"\nmkdir -p certifi\nx mv-fixtures mv target/fixtures certifi/\nr moved-key \"$PWD/certifi/fixtures/server.pem\"\nx mv-certifi mv \"$PWD/.venv/lib/python3.9/site-packages/certifi/cacert.pem\" \"$PWD/c2.pem\"\nx link-certifi ln \"$PWD/.venv/lib/python3.9/site-packages/certifi/cacert.pem\" \"$PWD/c3\"\nx mv-key-in mv \"$PWD/keys/server.pem\" \"$PWD/certifi/cacert.pem\"\n"
        );
        let (pl, out) = in_command_wall(&fx, &script);
        remove_work(&pl);
        expect(&out, &["read certifi ok", "read node-pem denied", "read top-cacert denied", "read cert denied", "read key denied", "read moved-key denied", "mv-certifi denied", "link-certifi denied", "mv-key-in denied"]);
    }

    /// Peer review (oc5), finding 1: a secret already named `cacert.pem` in a tree the protected walk skips (`target`,
    /// `node_modules`) can't be made readable by renaming its folder to `certifi`: the discovery walk finds it and its
    /// folders are guarded. The exemption is the command wall's only, and only for the project (never the temp or a
    /// tool's own folders, nor an OpenCode chat's wall). Only inside `sandbox-exec`, on a made-up home folder.
    #[test]
    fn a_stray_cacert_can_not_be_renamed_into_reach() {
        let mut s = spec(Tool::Opencode, true);
        s.secret_files = true;
        let cert = coool_core::chat::walls::public_cert_regexes(&levels(depth(&s.dir))).remove(0);
        let tmp_cert = coool_core::chat::walls::public_cert_regexes(&levels(depth(&s.tmp))).remove(0);
        assert!(!profile(&s).contains(&cert), "an OpenCode chat's wall has no certificate exemption");
        s.tool = Tool::Command;
        assert!(profile(&s).contains(&cert) && !profile(&s).contains(&tmp_cert), "the command wall's: the project only");
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-stray-cert");
        let p = canonical(&fx.proj);
        fx.mk(&[("code/app/target/fixtures/cacert.pem", "SECRET"), ("code/app/node_modules/x/keys/CACERT.PEM", "SECRET"), ("code/app/.venv/lib/certifi/cacert.pem", "PUBLIC")]);
        let g = project_guards(&p.to_string_lossy()).unwrap();
        let guarded = g.guarded.unwrap();
        for f in ["target/fixtures", "target", "node_modules/x/keys", "node_modules/x", "node_modules"] {
            assert!(guarded.contains(&format!("{}/{f}", p.display())), "{f}: {guarded:?}");
        }
        let script = format!("{HELPERS}r certifi \"$PWD/.venv/lib/certifi/cacert.pem\"\nx mv-to-certifi mv target/fixtures target/certifi\nr renamed \"$PWD/target/certifi/cacert.pem\"\nx mv-parent mv target target2\nx mv-keys mv node_modules/x/keys node_modules/x/certifi\nr keys-renamed \"$PWD/node_modules/x/certifi/CACERT.PEM\"\nx mv-keys-out mv node_modules/x/keys \"$TMPDIR/certifi\"\nr stray \"$PWD/target/fixtures/cacert.pem\"\n");
        let (pl, out) = in_command_wall(&fx, &script);
        remove_work(&pl);
        expect(&out, &["read certifi ok", "mv-to-certifi denied", "read renamed denied", "mv-parent denied", "mv-keys denied", "read keys-renamed denied", "mv-keys-out denied", "read stray denied"]);
        assert_eq!(std::fs::read_to_string(p.join("target/fixtures/cacert.pem")).unwrap(), "SECRET");
    }

    /// Peer review (oc5), finding 2: repositories are found in every tree (`target` too), and a nested one's hooks
    /// folder elsewhere in the project is kept. Where the hooks can't all be known (more than 64 repositories, a `.git`
    /// git can't answer for), neither the command wall nor a build chat's wall starts (a plan chat's does).
    #[test]
    fn nested_repositories_in_skipped_trees_keep_their_hooks() {
        let fx = Fx::new("cmd-nested-hooks");
        let p = canonical(&fx.proj);
        let dir = p.to_string_lossy().into_owned();
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        fx.mk(&[("code/app/tools/h/pre-commit", "#!/bin/sh\n")]);
        let n = p.join("target/dep");
        std::fs::create_dir_all(&n).unwrap();
        assert!(git_in(&n, &["init", "-q"]) && git_in(&n, &["config", "core.hooksPath", "../../tools/h"]));
        let g = project_guards(&dir).unwrap();
        assert!(g.unknown.is_none() && g.protect.contains(&format!("{dir}/tools/h")), "{g:?}");
        if sandbox() {
            let (pl, out) = in_command_wall(&fx, &format!("{HELPERS}w hooks \"{dir}/tools/h/pre-commit\"\nw hooks-new \"{dir}/tools/h/post-checkout\"\nw src \"{dir}/src/ok.rs\"\n"));
            remove_work(&pl);
            expect(&out, &["write hooks denied", "write hooks-new denied", "write src ok"]);
        }
        fx.stub(Tool::Opencode, "true");
        let acp = |mode: &str| plan(&a(&[mode, &dir, "--", "opencode", "acp", "--cwd", &dir, "--port", "45199"]), &fx.home, &fx.tmp);
        let cmd = || command_plan(&a(&[&dir, "--", "/bin/sh", "-c", "true"]), &fx.home, &fx.tmp);
        assert!(acp("workspace-write").is_ok() && cmd().is_ok());
        // A `.git` git can't answer for.
        fx.mk(&[("code/app/node_modules/x/.git", "gitdir: nowhere\n")]);
        let e = cmd().unwrap_err();
        assert!(e.contains("git couldn't answer") && e.contains("node_modules/x"), "{e}");
        assert!(acp("workspace-write").unwrap_err().contains("git couldn't answer"));
        assert!(acp("read-only").is_ok(), "a plan chat writes nothing");
        // Antigravity's chat form the same (APP_SPEC "Ladder 3.11").
        fx.stub(Tool::Antigravity, "true");
        let g = agy_g(&fx.home);
        let agy = |mode: &str| plan(&a(&[mode, &dir, "--", "agy", "acp", "--gemini-dir", &g]), &fx.home, &fx.tmp);
        assert!(agy("workspace-write").unwrap_err().contains("git couldn't answer"));
        assert!(agy("read-only").is_ok(), "an Antigravity plan chat writes nothing");
        std::fs::remove_file(p.join("node_modules/x/.git")).unwrap();
        // More repositories than the cap.
        for i in 0..=coool_core::chat::walls::MAX_NESTED_REPOS {
            std::fs::create_dir_all(p.join(format!("node_modules/p{i}/.git"))).unwrap();
        }
        assert!(cmd().unwrap_err().contains("more than 64 git repositories"));
        assert!(acp("workspace-write").is_err() && acp("read-only").is_ok());
    }

    /// Peer review (oc5), finding 5: pip's temporary-copy exception names this command's own fresh temp folder only:
    /// the same name in another folder of `.coool-tmp` (one that `core.hooksPath` names among them) can't be removed,
    /// and what the hooks setting keeps is denied again after the exception. Only inside `sandbox-exec`.
    #[test]
    fn pips_exception_is_this_commands_folder_only() {
        if !sandbox() {
            return;
        }
        let fx = Fx::new("cmd-pip-scope");
        let p = canonical(&fx.proj);
        if !git_in(&p, &["init", "-q"]) {
            return;
        }
        let (pl, _) = in_command_wall(&fx, "true");
        remove_work(&pl);
        let (hooks, other) = (p.join(".coool-tmp/aaaaaaaaaaaaaaaa"), p.join(".coool-tmp/bbbbbbbbbbbbbbbb"));
        for d in [&hooks, &other] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("tmpab12_xyzcacert.pem"), "x").unwrap();
        }
        assert!(git_in(&p, &["config", "core.hooksPath", ".coool-tmp/aaaaaaaaaaaaaaaa"]));
        let script = format!("{HELPERS}printf x > \"$TMPDIR/tmpab12_xyzcacert.pem\"\nx rm-own rm -f \"$TMPDIR/tmpab12_xyzcacert.pem\"\nx rm-hooks rm -f \"{h}/tmpab12_xyzcacert.pem\"\nx rm-other rm -f \"{o}/tmpab12_xyzcacert.pem\"\n", h = hooks.display(), o = other.display());
        let (pl, out) = in_command_wall(&fx, &script);
        let prof = pl.args[1].to_string_lossy().into_owned();
        remove_work(&pl);
        expect(&out, &["rm-own ok", "rm-hooks denied", "rm-other denied"]);
        assert!(hooks.join("tmpab12_xyzcacert.pem").exists() && other.join("tmpab12_xyzcacert.pem").exists());
        let allow = prof.find(";; pip's temporary copy").unwrap();
        assert!(prof[allow..].lines().nth(1).unwrap().contains(&format!("(subpath \"{}\")", pl.work.display())), "{}", &prof[allow..]);
        assert!(!prof.contains(&"[0-9a-f]".repeat(16)), "no pattern over every temp folder");
        let again = prof.rfind("(deny file-write-unlink\n").unwrap();
        assert!(again > allow && prof[again..].contains(&hooks.display().to_string()));
    }

    /// Before each command: coool's own program and the CLIs coool knows each have one name; a hard link anywhere
    /// (the project, say) refuses the command.
    #[test]
    fn a_hard_linked_program_refuses_the_command_wall() {
        let d = PathBuf::from(format!("/private/tmp/coool-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (home, proj) = (d.join("home"), d.join("proj"));
        for f in [home.join(".opencode/bin"), proj.clone(), d.join("app")] {
            std::fs::create_dir_all(f).unwrap();
        }
        let (oc, exe) = (home.join(".opencode/bin/opencode"), d.join("app/coool"));
        std::fs::write(&oc, "x").unwrap();
        std::fs::write(&exe, "x").unwrap();
        assert!(single_links(&home, Some(&exe)).is_ok());
        assert!(single_links(&home, None).is_err());
        std::fs::hard_link(&oc, proj.join("oc-alias")).unwrap();
        let e = single_links(&home, Some(&exe)).unwrap_err();
        assert!(e.contains("opencode's program") && e.contains("2 hard links"), "{e}");
        std::fs::remove_file(proj.join("oc-alias")).unwrap();
        std::fs::hard_link(&exe, proj.join("coool-alias")).unwrap();
        assert!(single_links(&home, Some(&exe)).unwrap_err().contains("coool's own program"));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn coool_core_free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }
}
