import { useEffect, useRef, useState } from "react";
import { api } from "../lib/backend";
import { setLadderStatus } from "../lib/ladder";
import { AGY_SIGN_IN } from "../lib/planRows";
import { Button } from "./primitives";

/** How long the button waits for the sign-in to land before it gives up asking (the person may still finish it). */
const WAIT_MS = 10 * 60_000;
const POLL_MS = 2_000;

/**
 * "Sign in to Antigravity for coool" (APP_SPEC "Ladder 3.15"): coool uses a sign-in of its own for Antigravity, never
 * the person's agy login. The button opens a Terminal window running agy's own sign-in inside coool's wall, then
 * watches for coool's sign-in to appear (its file's presence only) and reads Antigravity again once it does.
 */
export function AgySignInButton({ compact }: { compact?: boolean }) {
  const [st, setSt] = useState<{ state: "idle" } | { state: "waiting" } | { state: "error"; text: string }>({ state: "idle" });
  const timer = useRef<number | null>(null);
  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );
  const watch = (until: number) => {
    timer.current = window.setTimeout(() => {
      void api()
        .agySignedIn()
        .then(async (yes) => {
          if (yes) {
            setLadderStatus(await api().ladderRefresh("antigravity"));
            setSt({ state: "idle" });
          } else if (Date.now() < until) watch(until);
          else setSt({ state: "idle" });
        })
        .catch(() => (Date.now() < until ? watch(until) : setSt({ state: "idle" })));
    }, POLL_MS);
  };
  const start = () => {
    if (st.state === "waiting") return;
    setSt({ state: "waiting" });
    api()
      .agySignIn()
      .then(() => watch(Date.now() + WAIT_MS))
      .catch((e) => setSt({ state: "error", text: e instanceof Error ? e.message : String(e) }));
  };
  return (
    <span className="flex flex-wrap items-center gap-x-2 gap-y-1" data-agy-sign-in={st.state}>
      <Button variant="outline" onClick={start} disabled={st.state === "waiting"} title={AGY_SIGN_IN.note} data-agy-sign-in-button>
        {AGY_SIGN_IN.label}
      </Button>
      {st.state === "waiting" ? (
        <span className="text-small text-dim">{AGY_SIGN_IN.waiting}</span>
      ) : st.state === "error" ? (
        <span className="text-small text-busy-text">{st.text}</span>
      ) : compact ? null : (
        <span className="text-small text-faint">{AGY_SIGN_IN.note}</span>
      )}
    </span>
  );
}
