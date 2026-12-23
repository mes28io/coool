// A line at the top of the iPhone and Mac panels: another chat's agent is at work on the device shown here (the chats
// share it), with the way to that chat. Rules in lib/deviceTurn.ts (`deviceUser`).

import { useChats, chatTitle } from "../lib/chat";
import { deviceUser } from "../lib/deviceTurn";
import { displayTitle } from "../lib/format";
import { simTarget, usePresence } from "../lib/presence";
import { PROVIDER_SHORT } from "../lib/providers";
import { sessionKey } from "../lib/types";
import { useStore } from "../store";
import { Button, ProviderMark } from "./primitives";

const NONE: Record<number, number> = {};

export function DeviceUser({ chat, device, udid }: { chat: number | null; device: "iphone" | "mac"; udid: string }) {
  const touched = usePresence((s) => s.touched[simTarget(udid)] ?? NONE);
  const user = useChats((s) => {
    const st = useStore.getState();
    const shows = (id: number) => st.device[st.chatOwner[id] ?? `chat:${id}`]?.udid ?? null;
    return deviceUser({ chat, device, udid, chats: s.chats, touched, shows });
  });
  const provider = useChats((s) => (user === null ? null : (s.chats[user]?.provider ?? null)));
  const title = useStore((s) => {
    if (user === null) return "";
    const ses = s.allSessions.find((x) => sessionKey(x) === s.chatOwner[user]);
    const c = useChats.getState().chats[user];
    return (ses ? displayTitle(ses) : c && chatTitle(c)) || "Another chat";
  });
  if (user === null || !provider) return null;
  const thing = device === "mac" ? "this Mac" : "this iPhone";
  return (
    <div className="flex h-9 shrink-0 items-center gap-2 border-b border-hairline pl-3 pr-1.5 text-small" role="status" data-device-user={user}>
      <ProviderMark provider={provider} size={14} />
      <span className="flex min-w-0 flex-1 gap-1 text-dim" title={`${PROVIDER_SHORT[provider]} is using ${thing} in “${title}”`}>
        <span className="min-w-0 truncate font-medium text-fg">{title}</span>
        <span className="shrink-0">is using {thing}</span>
      </span>
      <Button className="h-[26px] shrink-0 px-2 text-small" onClick={() => useStore.getState().open({ kind: "chat", id: user })} title="Go to the chat that is using it">
        Go to chat
      </Button>
    </div>
  );
}
