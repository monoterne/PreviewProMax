import type { PDFDocumentProxy, PDFPageProxy } from 'pdfjs-dist';
import { makeSearchHit, type SearchHit } from './search';

type TextContent = Awaited<ReturnType<PDFPageProxy['getTextContent']>>;

// Find offsets exclude line breaks. Walk the sorted matches and breaks together.
function appendHits(hits: SearchHit[], page: number, content: TextContent, starts: number[], lengths: number[]) {
  let text = '';
  const breaks: number[] = [];
  for (const item of content.items) {
    if (!('str' in item)) continue;
    text += item.str;
    if (item.hasEOL) {
      breaks.push(text.length - breaks.length);
      text += '\n';
    }
  }
  let line = 0;
  starts.forEach((start, occurrence) => {
    const end = start + lengths[occurrence];
    while (line < breaks.length && breaks[line] <= start) line++;
    const displayStart = start + line;
    while (line < breaks.length && breaks[line] < end) line++;
    hits.push({ ...makeSearchHit(text, page, occurrence + 1, displayStart, end + line), start, end });
  });
}

export async function searchPdf(pdf: PDFDocumentProxy, query: string, signal: AbortSignal): Promise<SearchHit[]> {
  const { EventBus, PDFFindController, PDFLinkService } = await import('../.tmp/pdfjs/pdf_viewer.mjs');
  signal.throwIfAborted();
  // Our sidebar owns navigation; the find controller only supplies canonical offsets.
  class SearchLinks extends PDFLinkService {
    get page() { return 1; }
    set page(_value: number) {}
  }
  const eventBus = new EventBus();
  const links = new SearchLinks({ eventBus });
  links.setDocument(pdf);
  const controller = new PDFFindController({ eventBus, linkService: links, updateMatchesCountOnProgress: false });
  const hits: SearchHit[] = [];
  const pending = new Map<number, TextContent>();
  const extractionErrors: unknown[] = [];
  // Find only requests page text and treats extraction errors as empty pages.
  controller.setDocument({
    async getPage(number: number) {
      try {
        const page = await pdf.getPage(number);
        signal.throwIfAborted();
        const content = await page.getTextContent({ disableNormalization: true });
        pending.set(number - 1, content);
        return { getTextContent: async () => content };
      } catch (error) {
        extractionErrors.push(error);
        throw error;
      }
    },
  } as PDFDocumentProxy);
  // Consume each page as Find publishes its offsets, then release the text items.
  eventBus.on('updatetextlayermatches', ({ pageIndex }: { pageIndex: number }) => {
    const content = pending.get(pageIndex);
    if (!content) return;
    pending.delete(pageIndex);
    const starts = controller.pageMatches?.[pageIndex];
    if (starts?.length) appendHits(hits, pageIndex + 1, content, starts, controller.pageMatchesLength![pageIndex]);
  });
  try {
    await new Promise<void>((resolve, reject) => {
      const complete = () => { cleanup(); resolve(); };
      const abort = () => { cleanup(); reject(signal.reason); };
      const cleanup = () => { eventBus.off('updatefindmatchescount', complete); signal.removeEventListener('abort', abort); };
      eventBus.on('updatefindmatchescount', complete);
      signal.addEventListener('abort', abort, { once: true });
      eventBus.dispatch('find', { type: 'again', query, caseSensitive: false, entireWord: false, highlightAll: true, findPrevious: false, matchDiacritics: false });
    });
    if (extractionErrors.length) throw new Error('PDF text extraction failed.', { cause: extractionErrors[0] });
    signal.throwIfAborted();
    return hits;
  } finally {
    // Upstream supports null for disposal, although its generated typings omit it.
    controller.setDocument(null as unknown as PDFDocumentProxy);
  }
}
