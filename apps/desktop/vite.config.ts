import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// Tauri puts the result into the program, so there is no development server.
export default defineConfig({
  plugins: [react()],
  build: { target: "es2024", sourcemap: false, assetsInlineLimit: 0 },
  test: { environment: "node" },
});
