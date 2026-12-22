import { defineConfig } from "vitest/config";

// The relay's functions run in memory (convex-test): no deployment, no network, no credentials.
export default defineConfig({ test: { environment: "node", include: ["test/**/*.test.ts"], server: { deps: { inline: ["convex-test"] } } } });
