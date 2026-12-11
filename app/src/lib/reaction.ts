// Reactions: an agent's whole reply that is one emoji ("thanks" -> 👍) is shown as a badge on the person's message
// instead of as a message (CHAT_SPEC "Reactions"). The stored chat is untouched; only the timeline reads this.

const PICTO = /\p{Extended_Pictographic}/u;
// ©, ™ and the like are pictographic but plain text unless drawn as emoji.
const AS_EMOJI = /\p{Emoji_Presentation}|\uFE0F/u;
const FLAG = /^\p{Regional_Indicator}{2}$/u;
const KEYCAP = /^[0-9#*]️?⃣$/u;
const SEGMENTER = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** The emoji when `text` is exactly one (one grapheme cluster, whitespace around it ignored); else null. */
export function loneEmoji(text: string): string | null {
  const t = text.trim();
  if (!t || t.length > 40) return null;
  const seg = [...SEGMENTER.segment(t)];
  if (seg.length !== 1) return null;
  const g = seg[0].segment;
  // Digits, "#" and "*" alone are not emoji (they match \p{Emoji} but not Extended_Pictographic).
  return (PICTO.test(g) && AS_EMOJI.test(g)) || FLAG.test(g) || KEYCAP.test(g) ? g : null;
}
