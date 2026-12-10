import { defineConfig } from 'vite';
import solid from 'vite-plugin-solid';

export default defineConfig({
  base: '/ui/',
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
