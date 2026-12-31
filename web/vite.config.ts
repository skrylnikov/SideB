import { defineConfig } from "vite";

export default defineConfig({
  worker: { format: "es" },
  build: {
    rollupOptions: {
      output: {
        // Keep shared controls together instead of preloading a file per icon.
        manualChunks: {
          react: ["react-dom/client", "react", "react-virtuoso"],
          library: ["./src/LibraryView.tsx"],
        },
      },
    },
  },
  optimizeDeps: {
    include: [
      "@wasm-audio-decoders/flac",
      "ogg-opus-decoder",
      "mpg123-decoder",
    ],
  },
  server: {
    host: "127.0.0.1",
    proxy: { "/api": "http://127.0.0.1:3080" },
  },
});
