// Prefixes root-absolute public asset paths in the exported site with BASE_PATH.
import { readdirSync, readFileSync, statSync, writeFileSync } from 'fs';
import { join } from 'path';

const base = process.env.BASE_PATH || '';
const dir = process.argv[2] || 'out';
const pattern = /(["'`(=])\/(img|svg|meta|pages|videos)\//g;

const walk = (d) => readdirSync(d).flatMap((f) => (statSync(join(d, f)).isDirectory() ? walk(join(d, f)) : [join(d, f)]));

if (base) {
    let changed = 0;
    for (const file of walk(dir).filter((f) => /\.(html|js|css|json|webmanifest|txt)$/.test(f))) {
        const text = readFileSync(file, 'utf8');
        const out = text.replace(pattern, `$1${base}/$2/`);
        if (out !== text) {
            writeFileSync(file, out);
            changed += 1;
        }
    }
    console.log(`prefixed assets with ${base} in ${changed} files`);
}
