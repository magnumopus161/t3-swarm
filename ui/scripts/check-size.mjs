import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs';
import { resolve, join, extname } from 'node:path';
import { gzipSync } from 'node:zlib';

const DIST_DIR = resolve(import.meta.dirname, '..', 'dist');
const SPA_LIMIT_KB = 150;
const MCP_APP_LIMIT_KB = 155;

function gzipBytes(filePath) {
  const buf = readFileSync(filePath);
  return { raw: buf.byteLength, gz: gzipSync(buf, { level: 9 }).byteLength };
}

function fmtKb(bytes) {
  return `${(bytes / 1024).toFixed(2)} KB`;
}

if (!existsSync(DIST_DIR)) {
  console.error(`Missing dist directory: ${DIST_DIR}`);
  process.exit(1);
}

const indexPath = join(DIST_DIR, 'index.html');
const mcpAppPath = join(DIST_DIR, 'mcp-app.html');
const assetsDir = join(DIST_DIR, 'assets');

let spaTotalRaw = 0;
let spaTotalGz = 0;
const spaFiles = [];

if (existsSync(indexPath)) {
  const s = gzipBytes(indexPath);
  spaTotalRaw += s.raw;
  spaTotalGz += s.gz;
  spaFiles.push({ name: 'index.html', ...s });
} else {
  console.error('Missing dist/index.html');
  process.exit(1);
}

if (existsSync(assetsDir)) {
  for (const name of readdirSync(assetsDir).sort()) {
    const full = join(assetsDir, name);
    if (!statSync(full).isFile()) continue;
    const ext = extname(name).toLowerCase();
    if (ext === '.js' || ext === '.mjs' || ext === '.css') {
      const s = gzipBytes(full);
      spaTotalRaw += s.raw;
      spaTotalGz += s.gz;
      spaFiles.push({ name: `assets/${name}`, ...s });
    }
  }
}

console.log('=== t3-swarm UI Bundle Sizes ===');
console.log('SPA build (index.html + assets/*.{js,css}):');
for (const f of spaFiles) {
  console.log(`  - ${f.name}: raw ${fmtKb(f.raw)} | gzip ${fmtKb(f.gz)}`);
}
console.log(`  SPA total: raw ${fmtKb(spaTotalRaw)} | gzip ${fmtKb(spaTotalGz)} (limit <= ${SPA_LIMIT_KB} KB)`);

if (!existsSync(mcpAppPath)) {
  console.error('Missing dist/mcp-app.html');
  process.exit(1);
}

const mcpSize = gzipBytes(mcpAppPath);
console.log('MCP App single-file build:');
console.log(`  - mcp-app.html: raw ${fmtKb(mcpSize.raw)} | gzip ${fmtKb(mcpSize.gz)} (limit <= ${MCP_APP_LIMIT_KB} KB)`);

let failed = false;
if (spaTotalGz > SPA_LIMIT_KB * 1024) {
  console.error(`FAIL: SPA gzip size ${fmtKb(spaTotalGz)} exceeds ${SPA_LIMIT_KB} KB`);
  failed = true;
}
if (mcpSize.gz > MCP_APP_LIMIT_KB * 1024) {
  console.error(`FAIL: mcp-app.html gzip size ${fmtKb(mcpSize.gz)} exceeds ${MCP_APP_LIMIT_KB} KB`);
  failed = true;
}

if (failed) {
  process.exit(1);
}
console.log('PASS: All bundles within gzip size budgets.');
