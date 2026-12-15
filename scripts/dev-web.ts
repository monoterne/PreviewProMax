import index from '../index.html';
import { preparePdfjs } from './prepare-pdfjs';

await preparePdfjs();
const server = Bun.serve({
  hostname: '127.0.0.1',
  port: 5173,
  development: { hmr: true, console: false },
  routes: { '/': index },
});
console.log(`Web dev server listening at ${server.url}`);
