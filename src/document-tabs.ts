import { format, ui } from './i18n';
import { shortcutHint } from './shortcuts';

export type DocumentTabLabel = { id: string; name: string };

export function mountDocumentTabs(node: HTMLElement, onSelect: (id: string) => void, onClose: (id: string) => void, onNew: () => void) {
  const nativeAdaptiveTabs = (window as Window & { __PREVIEW_PRO_MAX_ADAPTIVE_TABS__?: boolean }).__PREVIEW_PRO_MAX_ADAPTIVE_TABS__;
  const adaptiveTabs = nativeAdaptiveTabs ?? navigator.platform.startsWith('Mac');
  node.innerHTML = `<div class="document-tabs"${adaptiveTabs ? ' data-layout="adaptive"' : ''}><div class="document-tab-list" role="tablist" aria-label="${ui.openDocuments}"></div><button id="new-tab" class="icon-button" aria-label="${ui.newTab}">+</button></div>`;
  node.querySelector<HTMLButtonElement>('#new-tab')!.onclick = onNew;
  const list = node.querySelector<HTMLElement>('.document-tab-list')!;
  shortcutHint(list, ['Ctrl+Tab', 'Ctrl+Shift+Tab']);
  const nodes = new Map<string, HTMLElement>();
  const revealActiveTab = () => list.querySelector('.document-tab[data-active="true"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  new ResizeObserver(revealActiveTab).observe(list);
  list.onkeydown = event => {
    const buttons = Array.from(list.querySelectorAll<HTMLButtonElement>('[role="tab"]'));
    const index = buttons.indexOf(event.target as HTMLButtonElement);
    if (index < 0) return;
    const next = event.key === 'ArrowRight' ? (index + 1) % buttons.length : event.key === 'ArrowLeft' ? (index + buttons.length - 1) % buttons.length : event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : -1;
    if (next >= 0) { event.preventDefault(); buttons[next].focus(); }
  };
  return {
    update(tabs: DocumentTabLabel[], active: string) {
      const activeChanged = nodes.get(active)?.dataset.active !== 'true';
      for (const [id, element] of nodes) if (!tabs.some(tab => tab.id === id)) { element.remove(); nodes.delete(id); }
      for (const tab of tabs) {
        let element = nodes.get(tab.id);
        if (!element) {
          element = document.createElement('div'); element.className = 'document-tab';
          element.innerHTML = '<button class="document-tab-title" role="tab" aria-controls="viewer"></button><button class="document-tab-close">×</button>';
          element.querySelector<HTMLButtonElement>('[role="tab"]')!.onclick = () => onSelect(tab.id);
          element.querySelector<HTMLButtonElement>('.document-tab-close')!.onclick = () => onClose(tab.id);
          nodes.set(tab.id, element); list.append(element);
        }
        element.dataset.active = String(tab.id === active);
        const title = element.querySelector<HTMLButtonElement>('[role="tab"]')!;
        title.id = `document-tab-${tab.id}`; title.textContent = tab.name; title.title = tab.name;
        title.dataset.state = tab.id === active ? 'active' : 'inactive';
        title.setAttribute('aria-selected', String(tab.id === active)); title.tabIndex = tab.id === active ? 0 : -1;
        const close = element.querySelector<HTMLButtonElement>('.document-tab-close')!;
        close.title = format(ui.closeDocument, { name: tab.name });
        close.setAttribute('aria-label', close.title);
        close.removeAttribute('aria-keyshortcuts');
        if (tab.id === active) shortcutHint(close, ['Mod+W']);
      }
      if (activeChanged) revealActiveTab();
      document.querySelector('#viewer')?.setAttribute('aria-labelledby', `document-tab-${active}`);
    },
  };
}
