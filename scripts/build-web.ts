import { rm } from 'node:fs/promises';
import { preparePdfjs } from './prepare-pdfjs';

await preparePdfjs();
await rm('dist', { recursive: true, force: true });

const { outputs } = await Bun.build({
  entrypoints: ['index.html'],
  outdir: 'dist',
  target: 'browser',
  splitting: true,
  minify: true,
});

console.log(`Built ${outputs.length} web assets in dist`);
