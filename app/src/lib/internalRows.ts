import type { Session, Shell } from "./types";

/** The CLI's own hung processes of a live session ("Claude Code itself", APP_SPEC "Background shells"); never jobs. */
export function internalOf(s: Pick<Session, "status" | "internal"> | null | undefined): Shell[] {
  return s && s.status !== "ended" ? (s.internal ?? []) : [];
}

/** A folder for the row: `~` for home, else the last two parts ("coool/app"). */
export function internalFolder(cwd: string | undefined, home?: string): string {
  if (!cwd) return "";
  if (home && cwd === home) return "~";
  const parts = cwd.split("/").filter(Boolean);
  return parts.slice(-2).join("/") || "/";
}

/** The row's one-line words: "git log --format=… -n 5" shown whole; the folder after it. */
export function internalLine(sh: Pick<Shell, "command" | "cwd">, home?: string): string {
  const f = internalFolder(sh.cwd, home);
  return f ? `${sh.command} · ${f}` : sh.command;
}
