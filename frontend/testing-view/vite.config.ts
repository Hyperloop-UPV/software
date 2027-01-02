import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react-swc";
import { defineConfig } from "vite";

// https://vite.dev/config/
export default defineConfig({
  plugins: [react(), tailwindcss()],
  base: "./",
  build: {
    rollupOptions: {
      // settings.html is the settings window of the mode selector
      input: ["index.html", "settings.html"],
    },
  },
  server: {
    port: 9000,
    host: true,
  },
});
