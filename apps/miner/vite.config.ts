import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The page of Lataris Miner (dist/, which the app embeds: src-tauri/tauri.conf.json frontendDist). `pnpm dev` shows it in
// a browser with a simulated miner (src/backend.ts), for a look at the screens; the app's own build talks to the
// native library through Tauri's commands.
export default defineConfig({
  plugins: [react()],
  build: {
    outDir: "dist",
    assetsDir: "assets",
    target: "es2022",
    sourcemap: false,
  },
  test: {
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
  },
});
