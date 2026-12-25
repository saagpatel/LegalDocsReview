import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "path";

const host = process.env.TAURI_DEV_HOST;

// `vite --mode mock` swaps Tauri for a made-up data layer so the pages can be looked at in a plain
// browser. The production build never uses this mode, so src/dev stays out of the bundle.
const mocked = (mode: string) =>
  mode === "mock"
    ? {
        "@tauri-apps/api/core": path.resolve(
          __dirname,
          "./src/dev/tauri-mock.ts",
        ),
        "@tauri-apps/plugin-dialog": path.resolve(
          __dirname,
          "./src/dev/tauri-dialog-mock.ts",
        ),
      }
    : {};

export default defineConfig(async ({ mode }) => ({
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      ...mocked(mode),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
}));
