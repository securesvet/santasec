import { defineConfig } from 'vite';
import solid from 'vite-plugin-solid';

export default defineConfig({
  publicDir: false,
  plugins: [solid()],
  build: {
    outDir: 'public/ui',
    emptyOutDir: true,
    target: 'es2022',
    rollupOptions: {
      input: 'frontend/main.jsx',
      output: { entryFileNames: 'app.js' },
    },
  },
});
