import { format, ui } from './i18n';
import { isAnnotationColor } from './annotation-colors';
import { mountDropdown } from './dropdown';
import { selectedMarkup, paintMarkup, overlaps, type Markup, type MarkupRange, type MarkupStyle } from './markup';
import { circleEnd, paintDrawings, pointOnPage, updateDrawing, validDrawing, type Drawing, type DrawingTool } from './drawings';
type AnnotationOptions = {
  pages: HTMLElement;
  viewer: HTMLElement;
  renderedText: WeakMap<HTMLElement, { divs: HTMLElement[]; strings: string[] }>;
  enabled: () => boolean;
  getRotation: () => number;
  toast: (message: string) => void;
};
const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;

export function mountAnnotations(options: AnnotationOptions) {
  const { pages, viewer, renderedText, enabled, getRotation, toast } = options;
  let selectedText: MarkupRange[] = [];
  let annotations: Markup[] = [];
  let annotationKey = '';
  let drawings: Drawing[] = [];
  let drawingKey = '';
  let drawingTool: DrawingTool = null;
  let drawingColor: string | null = null;
  let drawingWidth = 4;
  let activeDrawing: { drawing: Drawing; layer: SVGSVGElement; group: SVGGElement; pointerId: number } | null = null;

  function readAnnotations(key: string): Markup[] {
    if (!key) return [];
    try {
      const stored: unknown = JSON.parse(localStorage.getItem(key) || '[]');
      return Array.isArray(stored) ? stored.filter((item): item is Markup =>
        item && typeof item.page === 'number' && Number.isInteger(item.startItem) &&
        Number.isInteger(item.endItem) && typeof item.startOffset === 'number' &&
        typeof item.endOffset === 'number' &&
        (item.kind === 'highlight' ? isAnnotationColor(item.color) :
          ['yellow', 'green', 'blue', 'pink', 'underline', 'strike'].includes(item.kind))) : [];
    } catch { return []; }
  }
  function repaintAnnotations() {
    pages.querySelectorAll<HTMLElement>('.page-shell[data-rendered="true"]').forEach(shell => {
      const text = renderedText.get(shell);
      if (text) paintMarkup(shell, text, annotations);
    });
  }
  function readDrawings(key: string): Drawing[] {
    if (!key) return [];
    try {
      const stored: unknown = JSON.parse(localStorage.getItem(key) || '[]');
      return Array.isArray(stored) ? stored.filter(validDrawing) : [];
    } catch { return []; }
  }
  function repaintDrawings() {
    pages.querySelectorAll<HTMLElement>('.page-shell[data-rendered="true"]').forEach(shell =>
      paintDrawings(shell, drawings, getRotation(), drawingTool));
  }
  function saveDrawings() {
    try { localStorage.setItem(drawingKey, JSON.stringify(drawings)); }
    catch { toast(ui.unableToSaveDrawings); }
    repaintDrawings();
  }
  function captureSelectedText() {
    const selection = window.getSelection();
    if (!enabled() || !selection || selection.isCollapsed || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    const captured: MarkupRange[] = [];
    pages.querySelectorAll<HTMLElement>('.page-shell[data-rendered="true"]').forEach(shell => {
      if (!range.intersectsNode(shell)) return;
      const text = renderedText.get(shell);
      if (!text) return;
      const item = selectedMarkup(range, shell, text);
      if (item) captured.push(item);
    });
    if (captured.length) selectedText = captured;
  }
  viewer.addEventListener('pointerup', captureSelectedText);
  viewer.addEventListener('keyup', captureSelectedText);
  viewer.addEventListener('pointerdown', () => { selectedText = []; });
  const drawingControl = $('#drawing-control');
  const drawingToggle = $<HTMLButtonElement>('#drawing-toggle');
  const colorPreview = $('#drawing-color-preview');
  const drawingPanel = $('#drawing-menu');
  const drawingOptions = $('#drawing-options');
  const markupToggle = $<HTMLButtonElement>('#markup-toggle');
  const markupPanel = $('#markup-menu');
  const drawingColors = [...drawingPanel.querySelectorAll<HTMLButtonElement>('[data-draw-color]')];
  function showMarkup(show: boolean) {
    markupPanel.hidden = !show;
    drawingOptions.hidden = show;
    markupToggle.setAttribute('aria-expanded', String(show));
  }
  const drawingMenu = mountDropdown(drawingToggle, drawingPanel, () => showMarkup(false));
  drawingToggle.addEventListener('pointerdown', captureSelectedText);
  markupToggle.addEventListener('click', event => {
    if (!markupPanel.hidden) {
      showMarkup(false);
      markupToggle.focus({ preventScroll: true });
      return;
    }
    captureSelectedText();
    if (drawingTool) setDrawingTool(null);
    drawingMenu.open();
    showMarkup(true);
    if (event.detail === 0) {
      const current = drawingColors.find(swatch => swatch.dataset.drawColor === drawingColor);
      (current ?? drawingColors[0]).focus({ preventScroll: true });
    }
  });
  function applyMarkup(style: MarkupStyle | 'remove') {
    captureSelectedText();
    if (!selectedText.length) { toast(ui.selectTextFirst); return; }
    annotations = style === 'remove' ? annotations.filter(mark => !selectedText.some(item => overlaps(mark, item))) :
      [...annotations, ...selectedText.map(item => ({ ...item, ...style }))];
    try { localStorage.setItem(annotationKey, JSON.stringify(annotations)); }
    catch { toast(ui.unableToSaveMarkup); }
    repaintAnnotations();
    window.getSelection()?.removeAllRanges();
    selectedText = [];
    drawingMenu.close(true);
  }
  markupPanel.addEventListener('click', event => {
    const button = (event.target as Element).closest<HTMLButtonElement>('[data-markup]');
    if (!button) return;
    const kind = button.dataset.markup as 'underline' | 'strike' | 'remove';
    applyMarkup(kind === 'remove' ? kind : { kind });
  });
  const defaultDrawingIcon = drawingToggle.querySelector('svg')!;
  const drawingButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-draw-tool]')];
  function setDrawingColor(swatch: HTMLButtonElement | null) {
    drawingColor = swatch?.dataset.drawColor ?? null;
    drawingControl.style.setProperty('--drawing-color', drawingColor);
    drawingControl.classList.toggle('has-drawing-color', drawingColor !== null);
    colorPreview.setAttribute('aria-description', swatch?.getAttribute('aria-label') ?? ui.noColor);
    drawingColors.forEach(button => button.setAttribute('aria-pressed', String(button === swatch)));
  }
  function highlight(swatch: HTMLButtonElement) {
    setDrawingColor(swatch);
    applyMarkup({ kind: 'highlight', color: swatch.dataset.drawColor! });
  }
  function cancelActiveDrawing() {
    const active = activeDrawing;
    if (!active) return;
    activeDrawing = null;
    active.group.remove();
    if (active.layer.hasPointerCapture(active.pointerId)) active.layer.releasePointerCapture(active.pointerId);
  }
  function setDrawingTool(tool: DrawingTool) {
    cancelActiveDrawing();
    drawingTool = tool;
    drawingToggle.classList.toggle('selected', !!tool);
    drawingToggle.setAttribute('aria-label', tool ? format(ui.activeDrawingTool, { tool: ui[tool] }) : ui.drawingTools);
    const icon = drawingButtons.find(button => button.dataset.drawTool === tool)?.querySelector('svg');
    drawingToggle.replaceChildren(icon ? icon.cloneNode(true) : defaultDrawingIcon);
    drawingButtons.forEach(button => {
      button.setAttribute('aria-pressed', String(button.dataset.drawTool === tool));
    });
    repaintDrawings();
  }
  drawingPanel.addEventListener('click', event => {
    const button = (event.target as Element).closest<HTMLButtonElement>('[data-draw-tool], [data-draw-color], #reset-annotation-color, #drawing-done');
    if (!button) return;
    if (button.dataset.drawTool) {
      setDrawingTool(button.dataset.drawTool === drawingTool ? null : button.dataset.drawTool as DrawingTool);
      drawingMenu.close(true);
    } else if (button.id === 'reset-annotation-color') {
      setDrawingColor(null);
      drawingMenu.close(true);
    } else if (button.dataset.drawColor && !markupPanel.hidden) {
      highlight(button);
    } else if (button.dataset.drawColor) {
      setDrawingColor(button);
    } else {
      setDrawingTool(null);
      drawingMenu.close(true);
    }
  });
  $<HTMLSelectElement>('#drawing-width').addEventListener('change', event => {
    drawingWidth = Number((event.target as HTMLSelectElement).value);
  });
  drawingColors.forEach(button => {
    button.style.backgroundColor = button.dataset.drawColor!;
  });
  setDrawingColor(null);
  pages.addEventListener('pointerdown', event => {
    if (!drawingTool || (event.button !== 0 && event.pointerType !== 'touch')) return;
    const layer = (event.target as Element).closest<SVGSVGElement>('.drawing-layer');
    if (!layer) return;
    event.preventDefault();
    if (drawingTool === 'eraser') {
      const id = (event.target as Element).closest<SVGGElement>('[data-drawing-id]')?.dataset.drawingId;
      if (id) { drawings = drawings.filter(drawing => drawing.id !== id); saveDrawings(); }
      return;
    }
    if (!drawingColor) { toast(ui.chooseDrawingColor); return; }
    const shell = layer.closest<HTMLElement>('.page-shell')!;
    const start = pointOnPage(event, layer);
    const drawing: Drawing = { id: crypto.randomUUID(), page: Number(shell.dataset.page), kind: drawingTool,
      points: drawingTool === 'pencil' ? [start] : [start, start], rotation: getRotation(), color: drawingColor, width: drawingWidth };
    const group = document.createElementNS('http://www.w3.org/2000/svg', 'g');
    group.classList.add('drawing-preview');
    updateDrawing(group, drawing, getRotation());
    layer.appendChild(group);
    activeDrawing = { drawing, layer, group, pointerId: event.pointerId };
    layer.setPointerCapture(event.pointerId);
  });
  pages.addEventListener('pointermove', event => {
    const active = activeDrawing;
    if (!active || active.pointerId !== event.pointerId) return;
    event.preventDefault();
    const coalesced = active.drawing.kind === 'pencil' ? event.getCoalescedEvents?.() : undefined;
    const samples = coalesced?.length ? coalesced : [event];
    for (const sample of samples) {
      let point = pointOnPage(sample, active.layer);
      if (active.drawing.kind === 'circle') point = circleEnd(active.drawing.points[0], point, active.layer);
      if (active.drawing.kind === 'pencil') {
        const last = active.drawing.points.at(-1)!;
        if (active.drawing.points.length < 10000 && Math.hypot(point[0] - last[0], point[1] - last[1]) > 0.0005)
          active.drawing.points.push(point);
      } else active.drawing.points[1] = point;
    }
    updateDrawing(active.group, active.drawing, getRotation());
  });
  function finishDrawing(event: PointerEvent, cancel = false) {
    const active = activeDrawing;
    if (!active || active.pointerId !== event.pointerId) return;
    cancelActiveDrawing();
    if (cancel) return;
    const [start, end = start] = active.drawing.points;
    if (active.drawing.kind !== 'pencil' && Math.hypot(end[0] - start[0], end[1] - start[1]) < 0.002) return;
    drawings.push(active.drawing);
    saveDrawings();
  }
  pages.addEventListener('pointerup', event => finishDrawing(event));
  pages.addEventListener('pointercancel', event => finishDrawing(event, true));
  function activate(key: string) {
    selectedText = [];
    setDrawingTool(null);
    drawingMenu.close();
    annotationKey = key;
    annotations = readAnnotations(annotationKey);
    drawingKey = annotationKey.replace(/^pdf-markup:/, 'pdf-drawings:');
    drawings = readDrawings(drawingKey);
  }
  window.addEventListener('storage', event => {
    if (event.key === annotationKey) { annotations = readAnnotations(annotationKey); repaintAnnotations(); }
    if (event.key === drawingKey) { drawings = readDrawings(drawingKey); repaintDrawings(); }
  });
  return {
    activate,
    highlight,
    paintText: (shell: HTMLElement) => { const text = renderedText.get(shell); if (text) paintMarkup(shell, text, annotations); },
    paintDrawings: (shell: HTMLElement) => paintDrawings(shell, drawings, getRotation(), drawingTool),
    dismissDrawing: () => { if (!drawingTool) return false; setDrawingTool(null); return true; },
  };
}
