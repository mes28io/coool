import { test } from "node:test";
import assert from "node:assert/strict";
import { turnUses } from "./deviceTurn.ts";
import type { ChatItem } from "./chat.ts";

const A = "5266A558-FB0C-4141-96AF-8F46D7CDF906";
const B = "0E2EE2DF-902C-4B9E-94FF-CEAC6172B4DF";
const tool = (name: string, ts: number, command = "") => ({ kind: "tool", name, ts, input: { command } }) as unknown as ChatItem;
const chat = (turnStart: number | null, ...items: ChatItem[]) => ({ turnStart, items });

test("the panel's light stays on for the whole turn that used the device", () => {
  assert.equal(turnUses(chat(10, tool("mcp__coool-device__tap", 11), tool("Read", 90_000)), "iphone", A), true, "still on while it reads code after");
  assert.equal(turnUses(chat(null, tool("mcp__coool-device__tap", 11)), "iphone", A), false, "the turn ended");
  assert.equal(turnUses(chat(20, tool("mcp__coool-device__tap", 11), tool("Read", 21)), "iphone", A), false, "a turn before");
  assert.equal(turnUses(undefined, "iphone", A), false);
});

test("the iPhone, the Mac and the browser are told apart", () => {
  assert.equal(turnUses(chat(1, tool("mcp__coool-device__mac_click", 2)), "iphone", A), false);
  assert.equal(turnUses(chat(1, tool("mcp__coool-device__mac_click", 2)), "mac"), true);
  assert.equal(turnUses(chat(1, tool("mcp__coool-device__mac_install", 2)), "mac"), false, "only asks the person");
  assert.equal(turnUses(chat(1, tool("mcp__coool-device__browser_click", 2), tool("mcp__coool-device__show", 3)), "iphone", A), false);
});

test("simctl in a shell counts, for the simulator it names", () => {
  assert.equal(turnUses(chat(1, tool("Bash", 2, "xcrun simctl launch booted app.x")), "iphone", A), true);
  assert.equal(turnUses(chat(1, tool("Bash", 2, `xcrun simctl install ${A} x.app`)), "iphone", A), true);
  assert.equal(turnUses(chat(1, tool("Bash", 2, `xcrun simctl install ${B} x.app`)), "iphone", A), false);
  assert.equal(turnUses(chat(1, tool("Bash", 2, "xcrun simctl list devices")), "iphone", A), false, "only reads");
});
