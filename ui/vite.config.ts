import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Dev-only: serve ui/mock/*.json at /mock/* so the browser Tauri-mock
// (see docs/HANDOFF.md) can load fixture data. Kept outside public/ so the
// fixtures are NOT copied into dist/ and shipped inside the Tauri bundle.
const mockDir = fileURLToPath(new URL('./mock', import.meta.url));
const devMock: Plugin = {
  name: 'piiscan-dev-mock',
  apply: 'serve',
  configureServer(server) {
    server.middlewares.use('/mock', (req, res, next) => {
      const url = req.url ?? '';
      // Vite module imports of the same files carry a query (e.g. ?import) —
      // let Vite's own transform middleware serve those as ES modules.
      if (url.includes('?')) return next();
      const file = url.split('?')[0].replace(/^\/+/, '');
      if (!file || file.includes('..')) return next();
      try {
        const data = readFileSync(`${mockDir}/${file}`);
        res.setHeader('Content-Type', 'application/json');
        res.end(data);
      } catch {
        next();
      }
    });
  },
};

// https://vite.dev/config/
export default defineConfig({
  base: './',
  plugins: [svelte(), devMock],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    outDir: 'dist',
    target: 'es2022',
  },
});