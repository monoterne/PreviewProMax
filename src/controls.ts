import { ui } from './i18n';

export type SidebarTab = 'pages' | 'search' | 'contents';

// These nodes remain mounted: switching views never replaces an input or its listeners.
export function mountSidebarTabs(node: HTMLElement, onTabChange: (tab: SidebarTab, focusInput: boolean) => void) {
  const tabs: SidebarTab[] = ['pages', 'search', 'contents'];
  const labels = { pages: ui.pages, search: ui.find, contents: ui.contents };
  node.innerHTML = `<div class="sidebar-tabs-root">
    <div class="sidebar-tabs" role="tablist" aria-label="${ui.sidebarView}">${tabs.map(tab => `<button id="sidebar-${tab}" class="sidebar-tab" role="tab" aria-controls="pane-${tab}">${labels[tab]}</button>`).join('')}</div>
    <section id="pane-pages" class="sidebar-pane" role="tabpanel" aria-labelledby="sidebar-pages"><div class="sidebar-section-heading" id="thumb-count"></div><div id="thumbnails" class="thumbnails"></div></section>
    <section id="pane-search" class="sidebar-pane" role="tabpanel" aria-labelledby="sidebar-search">
      <label class="search-label" for="search-input">${ui.findInDocument}</label>
      <input id="search-input" class="search-input" type="search" placeholder="${ui.searchText}" autocomplete="off">
      <div class="search-navigation"><div id="search-status" class="search-status" role="status" aria-live="polite">${ui.enterSearchText}</div>
        <button id="previous-match" class="icon-button" aria-label="${ui.previousMatch}" disabled>↑</button>
        <button id="next-match" class="icon-button" aria-label="${ui.nextMatch}" disabled>↓</button></div>
      <div id="search-results" class="search-results"></div>
    </section>
    <section id="pane-contents" class="sidebar-pane" role="tabpanel" aria-labelledby="sidebar-contents"><div id="outline" class="outline">${ui.openToSeeContents}</div></section>
  </div>`;
  function setTab(selected: SidebarTab) {
    for (const tab of tabs) {
      const active = tab === selected;
      const button = node.querySelector<HTMLButtonElement>(`#sidebar-${tab}`)!;
      button.setAttribute('aria-selected', String(active)); button.tabIndex = active ? 0 : -1;
      button.dataset.state = active ? 'active' : 'inactive';
      const pane = node.querySelector<HTMLElement>(`#pane-${tab}`)!;
      pane.hidden = !active; pane.dataset.state = button.dataset.state;
    }
  }
  for (const [index, tab] of tabs.entries()) {
    const button = node.querySelector<HTMLButtonElement>(`#sidebar-${tab}`)!;
    button.onclick = () => { setTab(tab); onTabChange(tab, true); };
    button.onkeydown = event => {
      const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
      if (next < 0) return;
      event.preventDefault(); setTab(tabs[next]); onTabChange(tabs[next], false);
      node.querySelector<HTMLButtonElement>(`#sidebar-${tabs[next]}`)!.focus();
    };
  }
  setTab('pages');
  return { setTab };
}
