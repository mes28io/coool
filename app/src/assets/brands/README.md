# Provider marks

The marks coool shows next to sessions to say which service runs them.

| File | What | Source |
|---|---|---|
| `claude.svg` | The Claude mark, in its own orange (`#D97757`) | Anthropic's Claude Code editor extension, `resources/claude-logo.svg` (v2.1.84), copied unchanged |
| `openai.svg` | The OpenAI mark (used for Codex) | OpenAI's ChatGPT/Codex desktop app bundle (`app.asar`, `webview/assets/520ae36faaea.svg`, group "OpenAI Logo"). The path is unchanged; its fill is `currentColor` so it follows the text colour (the mark is monochrome), and a full-canvas clip rect that clipped nothing was dropped |

| `opencode.svg` | The OpenCode mark (frame with a lighter inner block) | https://opencode.ai/favicon.svg, same paths without the dark background square; fills are `currentColor` (inner block at 45% opacity) |
| `antigravity.svg` | The Antigravity arch, in the brand blue `#3186FF` | https://antigravity.google/favicon.svg, the arch path only (the gradient glows and the round background dropped), viewBox cropped to the arch |

The first two are rendered as is: no reshaping, no recolouring beyond the above.

Claude and the Claude mark are trademarks of Anthropic, PBC. OpenAI, Codex and the OpenAI mark are trademarks of OpenAI. They are used here only to identify the services coool connects to. These files are **not** covered by coool's MIT licence, and coool is not affiliated with or endorsed by Anthropic or OpenAI.
