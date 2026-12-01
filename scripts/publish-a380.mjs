// Builds the site for the A380 repo's Pages path and copies it into a gh-pages checkout: node scripts/publish-a380.mjs <gh-pages dir>
import { execSync } from 'child_process';
import { cpSync, readdirSync, rmSync, writeFileSync } from 'fs';
import { join } from 'path';

const dest = process.argv[2];
if (!dest) throw new Error('usage: node scripts/publish-a380.mjs <gh-pages dir>');
const env = { ...process.env, BASE_PATH: '/A380-For-X-Plane-12-Based-on-The-FBW-A380', MSYS_NO_PATHCONV: '1' };
rmSync('out', { recursive: true, force: true });
execSync('npx next build', { stdio: 'inherit', env });
execSync('node scripts/prefix-assets.mjs out', { stdio: 'inherit', env });
for (const f of readdirSync(dest)) if (f !== '.git') rmSync(join(dest, f), { recursive: true, force: true });
cpSync('out', dest, { recursive: true });
writeFileSync(join(dest, '.nojekyll'), '');
console.log(`site copied into ${dest}`);
