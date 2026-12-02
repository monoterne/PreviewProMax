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
type AnnotationEdit = { layer: 'drawing'; before: Drawing[]; after: Drawing[] } |
  { layer: 'markup'; before: Markup[]; after: Markup[] };
type HistoryAction = 'undo' | 'redo';
type History = Record<HistoryAction, AnnotationEdit[]> & { storedMarkup: string | null; storedDrawings: string | null };
const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;

export function mountAnnotations(options: AnnotationOptions) {
  const { pages, viewer, renderedText, enabled, getRotation, toast } = options;
  let selectedText: MarkupRange[] = [];
  let annotations: Markup[] = [];
  let annotationKey = '';
  let drawings: Drawing[] = [];
  let drawingKey = '';
  let storedMarkup: string | null = null;
  let storedDrawings: string | null = null;
  const histories = new Map<string, History>();
  const undoButton = $<HTMLButtonElement>('#annotation-undo');
  const redoButton = $<HTMLButtonElement>('#annotation-redo');
  let drawingTool: DrawingTool = null;
  let drawingColor: string | null = null;
  let drawingWidth = 4;
  let activeDrawing: { drawing: Drawing; layer: SVGSVGElement; group: SVGGElement; pointerId: number } | null = null;

  function readAnnotations(key: string): Markup[] {
    if (!key) return [];
    try {
      storedMarkup = localStorage.getItem(key);
      const stored: unknown = JSON.parse(storedMarkup || '[]');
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
      storedDrawings = localStorage.getItem(key);
      const stored: unknown = JSON.parse(storedDrawings || '[]');
      return Array.isArray(stored) ? stored.filter(validDrawing) : [];
    } catch { return []; }
  }
  function repaintDrawings() {
    pages.querySelectorAll<HTMLElement>('.page-shell[data-rendered="true"]').forEach(shell =>
      paintDrawings(shell, drawings, getRotation(), drawingTool));
  }
  function applyEdit(edit: AnnotationEdit, side: 'before' | 'after') {
    try {
      const value = JSON.stringify(edit[side]);
      if (edit.layer === 'drawing') {
        localStorage.setItem(drawingKey, value);
        storedDrawings = value;
      } else {
        localStorage.setItem(annotationKey, value);
        storedMarkup = value;
      }
    } catch {
      toast(edit.layer === 'drawing' ? ui.unableToSaveDrawings : ui.unableToSaveMarkup);
      return false;
    }
    if (edit.layer === 'drawing') {
      cancelActiveDrawing();
      drawings = edit[side];
      repaintDrawings();
    } else {
      annotations = edit[side];
      repaintAnnotations();
    }
    return true;
  }
  function rememberStoredEdits(history: History) {
    history.storedMarkup = storedMarkup;
    history.storedDrawings = storedDrawings;
  }
  function updateHistoryControls() {
    const history = histories.get(annotationKey);
    undoButton.disabled = !history?.undo.length;
    redoButton.disabled = !history?.redo.length;
  }
  function syncStoredEdits() {
    if (!annotationKey) return;
    let markupChanged: boolean, drawingsChanged: boolean;
    try {
      markupChanged = storedMarkup !== localStorage.getItem(annotationKey);
      drawingsChanged = storedDrawings !== localStorage.getItem(drawingKey);
    } catch { return; }
    if (!markupChanged && !drawingsChanged) return;
    histories.delete(annotationKey);
    if (markupChanged) { annotations = readAnnotations(annotationKey); repaintAnnotations(); }
    if (drawingsChanged) {
      cancelActiveDrawing();
      drawings = readDrawings(drawingKey);
      repaintDrawings();
    }
    updateHistoryControls();
  }
  function recordEdit(edit: AnnotationEdit) {
    if (!applyEdit(edit, 'after')) return;
    let history = histories.get(annotationKey);
    if (!history) histories.set(annotationKey, history = { undo: [], redo: [], storedMarkup, storedDrawings });
    rememberStoredEdits(history);
    history.undo.push(edit);
    if (history.undo.length > 100) history.undo.shift();
    history.redo.length = 0;
    updateHistoryControls();
  }
  function stepHistory(action: HistoryAction) {
    syncStoredEdits();
    const history = histories.get(annotationKey);
    const edit = history?.[action].at(-1);
    if (!history || !edit) return false;
    const undoing = action === 'undo';
    if (!applyEdit(edit, undoing ? 'before' : 'after')) return true;
    history[action].pop();
    history[undoing ? 'redo' : 'undo'].push(edit);
    rememberStoredEdits(history);
    const button = undoing ? undoButton : redoButton;
    const wasFocused = document.activeElement === button;
    updateHistoryControls();
    if (wasFocused && button.disabled) (undoing ? redoButton : undoButton).focus({ preventScroll: true });
    toast(undoing ? ui.editUndone : ui.editRedone);
    return true;
  }
  undoButton.addEventListener('click', () => stepHistory('undo'));
  redoButton.addEventListener('click', () => stepHistory('redo'));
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
    syncStoredEdits();
    const next = style === 'remove' ? annotations.filter(mark => !selectedText.some(item => overlaps(mark, item))) :
      [...annotations, ...selectedText.map(item => ({ ...item, ...style }))];
    if (next.length !== annotations.length) recordEdit({ layer: 'markup', before: annotations, after: next });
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
      if (id) {
        syncStoredEdits();
        const next = drawings.filter(drawing => drawing.id !== id);
        if (next.length !== drawings.length) recordEdit({ layer: 'drawing', before: drawings, after: next });
      }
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
    syncStoredEdits();
    recordEdit({ layer: 'drawing', before: drawings, after: [...drawings, active.drawing] });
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
    const history = histories.get(annotationKey);
    if (history && (history.storedMarkup !== storedMarkup || history.storedDrawings !== storedDrawings)) histories.delete(annotationKey);
    updateHistoryControls();
  }
  window.addEventListener('storage', event => {
    if (event.storageArea !== localStorage) return;
    if (event.key === null || event.key === annotationKey || event.key === drawingKey) syncStoredEdits();
  });
  return {
    activate,
    forgetHistory: (key: string) => histories.delete(key),
    stepHistory,
    highlight,
    paintText: (shell: HTMLElement) => { const text = renderedText.get(shell); if (text) paintMarkup(shell, text, annotations); },
    paintDrawings: (shell: HTMLElement) => paintDrawings(shell, drawings, getRotation(), drawingTool),
    dismissDrawing: () => { if (!drawingTool) return false; setDrawingTool(null); return true; },
  };
}
