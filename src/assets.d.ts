declare module '*.css';

declare module '*/pdfjs/pdf_viewer.mjs' {
  export * from 'pdfjs-dist/legacy/web/pdf_viewer.mjs';
}

declare module '*/pdf.worker.mjs' {
  const url: string;
  export default url;
}

declare module '*/pdf.renderer.mjs' {
  const url: string;
  export default url;
}
