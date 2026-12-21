// Release guard: the browser dev mock (src/lib/dev-mock.ts + ui/mock fixtures)
// must never ship in a production bundle. It is only imported behind
// `import.meta.env.DEV && !__TAURI_INTERNALS__`, so a normal `vite build`
// strips it entirely — this script proves that, mechanically.
//
// Runs automatically as part of `npm run build`; exits non-zero (failing the
// release) if any dev-mock code or fixture data leaks into dist/.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, basename } from 'node:path';
import { fileURLToPath } from 'node:url';

const dist = fileURLToPath(new URL('../dist/', import.meta.url));
const SENTINEL = '__PIISCAN_DEV_MOCK__'; // must match DEV_MOCK_SENTINEL in src/lib/dev-mock.ts
const CHUNK_RE = /dev-mock/i; // vite names the dynamic-import chunk after the module

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else out.push(p);
  }
  return out;
}

let files;
try {
  files = walk(dist);
} catch {
  console.error('✗ check:no-mock: dist/ not found — run `vite build` first');
  process.exit(1);
}

const leaks = [];
for (const f of files) {
  if (CHUNK_RE.test(basename(f))) leaks.push(`chunk name: ${f}`);
  if (readFileSync(f, 'utf8').includes(SENTINEL)) leaks.push(`sentinel in content: ${f}`);
}

if (leaks.length) {
  console.error(`✗ dev-mock leaked into dist/ (${leaks.length} hit(s)):\n  ${leaks.join('\n  ')}`);
  process.exit(1);
}
console.log(`✓ check:no-mock OK — ${files.length} files in dist/, no dev-mock code or fixtures`);