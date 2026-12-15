import { transform } from 'esbuild';

const legacy = 'node_modules/pdfjs-dist/legacy';

export async function prepareViewer() {
  // Safari 16 must parse the Find module even though we never call its autolinker.
  const viewer = await Bun.file(`${legacy}/web/pdf_viewer.mjs`).text();
  const { code } = await transform(viewer, {
    supported: { 'regexp-set-notation': false },
    legalComments: 'inline',
  });
  return code;
}

export async function preparePdfjs() {
  const shim = await transform(await Bun.file('src/compatibility.ts').text(), {
    loader: 'ts', format: 'iife', minify: true,
  });
  for (const name of ['pdf.worker', 'pdf.renderer']) {
    const worker = Bun.file(`${legacy}/build/${name}.min.mjs`);
    await Bun.write(`.tmp/pdfjs/${name}.mjs`, shim.code + await worker.text());
  }
  await Bun.write('.tmp/pdfjs/pdf_viewer.mjs', await prepareViewer());
}
