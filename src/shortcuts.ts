const primary = navigator.platform.startsWith('Mac') ? 'Meta' : 'Control';
const keyLabels: Record<string, string> = {
  ArrowLeft: '←', ArrowRight: '→', PageUp: 'Page Up', PageDown: 'Page Down',
  Escape: 'Esc', Equals: '=', Plus: '+', Minus: '−',
};

export function isEditing(target: Element | null) {
  return !!target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])');
}

function displayKey(shortcut: string) {
  return shortcut.split('+').map(part => keyLabels[part] ?? part).join('+')
    .replace('Mod+', primary === 'Meta' ? '⌘' : 'Ctrl+');
}

export function shortcutHint(element: HTMLElement, keys: string[]) {
  const label = element.title || element.getAttribute('aria-label') || element.textContent?.trim();
  element.title = `${label} (${keys.map(displayKey).join(' / ')})`;
  element.setAttribute('aria-keyshortcuts', keys.map(key => key.replace('Mod+', `${primary}+`)
    .replace('Ctrl+', 'Control+').replace('Equals', '=').replace('Minus', '-')).join(' '));
  if (element.matches('button:not(.icon-button)') && element.closest('.drawing-menu')) {
    const hint = document.createElement('kbd');
    hint.className = 'shortcut-key';
    hint.setAttribute('aria-hidden', 'true');
    hint.textContent = displayKey(keys[0]).replace('Shift+', '⇧').replace('Backspace', '⌫');
    element.append(hint);
  }
}

export function mountShortcuts() {
  const actions = new Map<string, () => boolean | void>();
  const repeatable = new Set(['ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Mod+Equals', 'Mod+Plus', 'Mod+Minus']);
  function add(keys: string[], run: () => boolean | void) {
    for (const key of keys) actions.set(key, run);
  }
  function button(selector: string, keys: string[], available?: () => boolean) {
    const buttons = [...document.querySelectorAll<HTMLButtonElement>(selector)];
    buttons.forEach(element => shortcutHint(element, keys));
    add(keys, () => {
      const target = buttons.find(element => !element.disabled && (available?.() ?? element.getClientRects().length > 0));
      if (!target) return false;
      target.click();
    });
  }

  window.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.isComposing || event.altKey || (event.metaKey && event.ctrlKey) ||
      document.querySelector('dialog[open]')) return;
    const target = event.target instanceof Element ? event.target : null;
    const modified = event.metaKey || event.ctrlKey;
    if (!modified && event.key !== 'F3' && isEditing(target)) return;
    if (event.key.startsWith('Arrow') && target?.closest('button, [role=tab], a[href]')) return;

    let key = event.key;
    if (key === '+') key = 'Plus';
    else if (key === '=') key = 'Equals';
    else if (key === '-') key = 'Minus';
    else if (key.length === 1) {
      if (/^[a-z0-9]$/i.test(key)) key = key.toUpperCase();
      else if (/^Digit[0-9]$/.test(event.code)) key = event.code.slice(5);
      else if (/^Key[A-Z]$/.test(event.code)) key = event.code.slice(3);
    }

    if (modified && (key === 'Z' || key === 'Y') && isEditing(target)) return;

    const modifier = event.ctrlKey && key === 'Tab' ? 'Ctrl+' : modified ? 'Mod+' : '';
    const shortcut = `${modifier}${event.shiftKey && key !== 'Plus' ? 'Shift+' : ''}${key}`;
    const run = actions.get(shortcut);
    if (!run) return;
    if (event.repeat && !repeatable.has(shortcut)) { event.preventDefault(); return; }
    if (run() !== false) event.preventDefault();
  });
  return { add, button };
}
