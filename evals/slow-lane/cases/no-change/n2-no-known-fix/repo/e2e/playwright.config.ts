import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  use: { baseURL: "http://localhost:5173" },
  webServer: { command: "yarn vite --port 5173", port: 5173 },
});
