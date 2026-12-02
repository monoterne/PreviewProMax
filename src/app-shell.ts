import { isTauri } from '@tauri-apps/api/core';
import { language, ui } from './i18n';

const paths: Record<string, string> = {
  moon: '<path d="M20.5 14.4A9 9 0 0 1 9.6 3.5a9 9 0 1 0 10.9 10.9Z"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/>',
  invert: '<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16Z" fill="currentColor" stroke="none"/>',
  pencil: '<path d="m15 4 5 5M4 20l5-1L20 8a2 2 0 0 0-5-5L4 14v6Z"/>',
  rectangle: '<rect x="4" y="5" width="16" height="14" rx="2"/>',
  circle: '<circle cx="12" cy="12" r="8"/>',
  eraser: '<path d="m7 21-4.3-4.3a2.4 2.4 0 0 1 0-3.4L13.3 2.7a2.4 2.4 0 0 1 3.4 0l4.6 4.6a2.4 2.4 0 0 1 0 3.4L11 21H7ZM6.5 9.5l8 8M11 21h10"/>',
  highlight: '<path d="m9 11 7-7 5 5-7 7M9 11l5 5-3 3-5-5 3-3ZM3 21h8M6 14l-3 6 6-3"/>',
  file: '<path d="M7 2.75h6l4.25 4.25V20a1.25 1.25 0 0 1-1.25 1.25H7A1.25 1.25 0 0 1 5.75 20V4A1.25 1.25 0 0 1 7 2.75Z"/><path d="M13 3v4.5h4.25M8.5 12h6M8.5 15.5h6"/>',
  window: '<rect x="7" y="7" width="14" height="14" rx="2"/><path d="M16 7V4a1 1 0 0 0-1-1H4a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h3"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z"/>',
  panel: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>',
  search: '<circle cx="10.8" cy="10.8" r="6.2"/><path d="m15.5 15.5 5 5"/>',
  minus: '<path d="M5 12h14"/>',
  plus: '<path d="M5 12h14M12 5v14"/>',
  chevronLeft: '<path d="m15 18-6-6 6-6"/>',
  chevronRight: '<path d="m9 18 6-6-6-6"/>',
  rotate: '<path d="M20 11a8 8 0 1 1-2.6-5.9M20 4v5h-5"/>',
  fit: '<path d="M8 3H4a1 1 0 0 0-1 1v4m13-5h4a1 1 0 0 1 1 1v4M3 16v4a1 1 0 0 0 1 1h4m13-5v4a1 1 0 0 1-1 1h-4"/>'
};
function icon(name: string, size = 18) { return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths[name]}</svg>`; }
export function mountApp(app: HTMLDivElement) {
  const systemTheme = window.matchMedia('(prefers-color-scheme: dark)');
  const appearance = {
    dark: systemTheme.matches,
    lightPages: localStorage.getItem('light-pages') === 'true',
    invertImages: localStorage.getItem('invert-images') !== 'false',
  };
  const darkPages = appearance.dark && !appearance.lightPages;
  const macHeader = isTauri() && navigator.platform.startsWith('Mac');
  document.documentElement.lang = language;
  document.documentElement.dataset.theme = appearance.dark ? 'dark' : 'light';
  document.documentElement.dataset.pageTheme = darkPages ? 'dark' : 'light';
  document.documentElement.dataset.invertImages = String(appearance.invertImages);
  app.innerHTML = `
  <header class="toolbar"${macHeader ? ' data-window-controls="macos" data-tauri-drag-region="deep"' : ''}>
    <div class="toolbar-left">
      <button id="sidebar-toggle" class="icon-button" aria-label="${ui.toggleSidebar}" aria-controls="sidebar" aria-expanded="false" title="${ui.toggleSidebar}" disabled>${icon('panel')}</button>
      <span id="document-title" class="toolbar-title" dir="auto" hidden></span>
    </div>
    <div class="toolbar-center" id="navigation" role="group" aria-label="${ui.pageNavigationAndZoom}" data-tauri-drag-region="false" hidden>
      <button class="icon-button" id="previous-page" aria-label="${ui.previousPage}" title="${ui.previousPage}">${icon('chevronLeft')}</button>
      <div class="page-input-wrap"><input id="page-number" type="number" min="1" aria-label="${ui.pageNumber}"><span id="page-total">/ 0</span></div>
      <button class="icon-button" id="next-page" aria-label="${ui.nextPage}" title="${ui.nextPage}">${icon('chevronRight')}</button>
      <span class="toolbar-divider"></span>
      <button class="icon-button" id="zoom-out" aria-label="${ui.zoomOut}" title="${ui.zoomOut}">${icon('minus')}</button>
      <span id="zoom-label" class="zoom-label">100%</span>
      <button class="icon-button" id="zoom-in" aria-label="${ui.zoomIn}" title="${ui.zoomIn}">${icon('plus')}</button>
      <button class="icon-button" id="fit-width" aria-label="${ui.fitWidth}" title="${ui.fitWidth}">${icon('fit')}</button>
    </div>
    <div class="toolbar-right">
      <div class="drawing-control document-tool" id="drawing-control" hidden>
        <button class="icon-button" id="drawing-toggle" aria-label="${ui.drawingTools}" aria-expanded="false" aria-controls="drawing-menu" title="${ui.drawingTools}">${icon('pencil')}</button>
        <div class="drawing-menu" id="drawing-menu" data-tauri-drag-region="false" hidden>
          <div class="drawing-tools" role="group" aria-label="${ui.drawingTool}">
            <button type="button" data-draw-tool="pencil" aria-label="${ui.pencil}" title="${ui.pencil}">${icon('pencil')}</button>
            <button type="button" data-draw-tool="rectangle" aria-label="${ui.rectangle}" title="${ui.rectangle}">${icon('rectangle')}</button>
            <button type="button" data-draw-tool="circle" aria-label="${ui.circle}" title="${ui.circle}">${icon('circle')}</button>
            <button type="button" data-draw-tool="eraser" aria-label="${ui.eraser}" title="${ui.eraser}">${icon('eraser')}</button>
          </div>
          <div class="drawing-options">
            <span>${ui.color}</span>
            <div class="drawing-colors" aria-label="${ui.drawingColor}">
              <button type="button" data-draw-color="#e24b46" aria-label="${ui.red}" title="${ui.red}"></button>
              <button type="button" data-draw-color="#2672d9" aria-label="${ui.blue}" title="${ui.blue}"></button>
              <button type="button" data-draw-color="#23834b" aria-label="${ui.green}" title="${ui.green}"></button>
              <button type="button" data-draw-color="#252525" aria-label="${ui.black}" title="${ui.black}"></button>
              <button type="button" data-draw-color="#ffffff" aria-label="${ui.white}" title="${ui.white}"></button>
            </div>
            <label for="drawing-width">${ui.lineWidth}</label>
            <select id="drawing-width" aria-label="${ui.drawingLineWidth}"><option value="2">${ui.thin}</option><option value="4" selected>${ui.medium}</option><option value="8">${ui.thick}</option></select>
          </div>
          <button type="button" id="drawing-done" class="drawing-done">${ui.doneDrawing}</button>
        </div>
      </div>
      <div class="markup-control document-tool" id="markup-control" hidden>
        <button class="icon-button" id="markup-toggle" aria-label="${ui.markupSelectedText}" aria-expanded="false" aria-controls="markup-menu" title="${ui.markupSelectedText}">${icon('highlight')}</button>
        <div class="markup-menu" id="markup-menu" data-tauri-drag-region="false" hidden>
          <span class="markup-heading">${ui.selectedText}</span>
          <div class="markup-colors" aria-label="${ui.highlightColor}">
            <button type="button" class="markup-choice markup-yellow" data-markup="yellow" aria-label="${ui.highlightYellow}" title="${ui.highlightYellow}"></button>
            <button type="button" class="markup-choice markup-green" data-markup="green" aria-label="${ui.highlightGreen}" title="${ui.highlightGreen}"></button>
            <button type="button" class="markup-choice markup-blue" data-markup="blue" aria-label="${ui.highlightBlue}" title="${ui.highlightBlue}"></button>
            <button type="button" class="markup-choice markup-pink" data-markup="pink" aria-label="${ui.highlightPink}" title="${ui.highlightPink}"></button>
          </div>
          <button type="button" class="markup-menu-item" data-markup="underline">${ui.underline}</button>
          <button type="button" class="markup-menu-item" data-markup="strike">${ui.strikethrough}</button>
          <button type="button" class="markup-menu-item" data-markup="remove">${ui.removeMarkup}</button>
        </div>
      </div>
      <button class="icon-button document-tool" id="search-toggle" aria-label="${ui.findInDocument}" title="${ui.findInDocument}" hidden>${icon('search')}</button>
      <button class="icon-button document-tool" id="rotate" aria-label="${ui.rotatePages}" title="${ui.rotateClockwise}" hidden>${icon('rotate')}</button>
      <button class="icon-button" id="dark-mode-toggle" aria-label="${ui.darkMode}" aria-pressed="${appearance.dark}" title="${ui.darkMode}">${icon('moon')}</button>
      <button class="icon-button" id="light-pages-toggle" aria-label="${ui.lightPages}" aria-pressed="${appearance.lightPages}" title="${ui.lightPages}"${appearance.dark ? '' : ' disabled'}>${icon('sun')}</button>
      <button class="icon-button" id="invert-images-toggle" aria-label="${ui.invertImages}" aria-pressed="${appearance.invertImages}" title="${ui.invertImages}"${darkPages ? '' : ' disabled'}>${icon('invert')}</button>
      <button id="open-button" class="open-button" aria-label="${ui.openPdf}">${icon('folder', 16)}<span>${ui.open}</span></button>
    </div>
  </header>
  <div class="document-bar"><div id="document-tabs-root"></div><button id="new-window" class="icon-button" aria-label="${ui.newWindow}" title="${ui.newWindow} (⌘/Ctrl+N)">${icon('window')}</button></div>
  <div class="workspace">
    <aside class="sidebar" id="sidebar" aria-label="${ui.documentNavigation}" hidden><div id="sidebar-tabs-root"></div></aside>
    <main id="viewer" class="viewer" role="tabpanel">
      <div id="welcome" class="welcome">
        <div class="empty-icon">${icon('file', 24)}</div>
        <h1>${ui.openAPdf}</h1>
        <button id="welcome-open" class="open-button">${icon('folder', 16)}<span>${ui.chooseFile}</span></button>
        <p>${ui.dropHere}</p>
        <section id="recent-windows" class="recent-windows" aria-label="${ui.previouslyOpenWindows}" hidden>
          <h2>${ui.previouslyOpenWindows}</h2>
          <div id="recent-window-list"></div>
        </section>
      </div>
      <div id="pages" class="pages" hidden></div>
    </main>
  </div>
  <div id="drop-overlay" class="drop-overlay" hidden><div>${icon('file', 28)}<strong>${ui.dropToOpen}</strong></div></div>
  <dialog id="password-dialog" class="password-dialog" aria-labelledby="password-title">
    <form method="dialog">
      <h2 id="password-title">${ui.passwordRequired}</h2>
      <p id="password-message">${ui.enterPassword}</p>
      <label for="pdf-password">${ui.password}</label>
      <input id="pdf-password" type="password" autocomplete="off" />
      <div class="password-actions">
        <button id="password-cancel" class="open-button" type="button">${ui.cancel}</button>
        <button class="open-button" value="open">${ui.open}</button>
      </div>
    </form>
  </dialog>
  <div id="toast" class="toast" role="status" hidden></div>
  `;

  return { systemTheme, appearance };
}
