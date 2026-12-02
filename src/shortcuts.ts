const primary = navigator.platform.startsWith('Mac') ? 'Meta' : 'Control';
const keyLabels: Record<string, string> = {
  ArrowLeft: '←', ArrowRight: '→', PageUp: 'Page Up', PageDown: 'Page Down',
  Escape: 'Esc', Equals: '=', Plus: '+', Minus: '−',
};
const hints = new WeakMap<HTMLElement, { label: string; keys: string[] }>();

export function isEditing(target: Element | null) {
  return !!target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])');
}

function displayKey(shortcut: string) {
  return shortcut.split('+').map(part => keyLabels[part] ?? part).join('+')
    .replace('Mod+', primary === 'Meta' ? '⌘' : 'Ctrl+');
}

export function shortcutKeycap(key: string) {
  const cap = document.createElement('kbd');
  cap.className = 'shortcut-key';
  cap.setAttribute('aria-hidden', 'true');
  cap.textContent = displayKey(key).replace('Shift+', '⇧').replace('Backspace', '⌫');
  return cap;
}

export function shortcutHint(element: HTMLElement, keys: string[]) {
  const label = element.title || element.getAttribute('aria-label') || element.textContent?.trim() || '';
  hints.set(element, { label, keys });
  element.removeAttribute('title');
  element.setAttribute('aria-keyshortcuts', keys.map(key => key.replace('Mod+', `${primary}+`)
    .replace('Ctrl+', 'Control+').replace('Equals', '=').replace('Minus', '-')).join(' '));
  if (element.matches('button:not(.icon-button)') && element.closest('.drawing-menu')) {
    element.append(shortcutKeycap(keys[0]));
  }
}

function mountShortcutTooltip() {
  const tooltip = document.createElement('div');
  tooltip.id = 'shortcut-tooltip';
  tooltip.hidden = true;
  tooltip.setAttribute('aria-hidden', 'true');
  let active: HTMLElement | null = null;
  let timer: number | undefined;
  function hide() {
    active = null;
    window.clearTimeout(timer);
    tooltip.hidden = true;
  }
  function show(target: EventTarget | null) {
    const element = target instanceof Element ? target.closest<HTMLElement>('[aria-keyshortcuts], [title]') : null;
    if (element === active) return;
    hide();
    const hint = element && hints.get(element);
    if (!element || !hint || !element.hasAttribute('aria-keyshortcuts')) return;
    active = element;
    timer = window.setTimeout(() => {
      if (!element.getClientRects().length || !element.hasAttribute('aria-keyshortcuts')) { hide(); return; }
      tooltip.replaceChildren(hint.label, ...hint.keys.map(shortcutKeycap));
      (element.closest('dialog[open]') ?? document.body).append(tooltip);
      tooltip.hidden = false;
      const bounds = element.getBoundingClientRect();
      const left = bounds.left + (bounds.width - tooltip.offsetWidth) / 2;
      const below = bounds.bottom + 6;
      tooltip.style.left = `${Math.max(8, Math.min(left, window.innerWidth - tooltip.offsetWidth - 8))}px`;
      tooltip.style.top = `${below + tooltip.offsetHeight <= window.innerHeight - 8 ? below :
        Math.max(8, bounds.top - tooltip.offsetHeight - 6)}px`;
    }, 400);
  }
  document.addEventListener('pointerover', event => { if (event.pointerType !== 'touch') show(event.target); });
  document.addEventListener('pointerout', event => {
    if (active && (!(event.relatedTarget instanceof Node) || !active.contains(event.relatedTarget))) hide();
  });
  document.addEventListener('focusin', event => {
    if (event.target instanceof Element && event.target.matches(':focus-visible')) show(event.target);
  });
  document.addEventListener('focusout', hide);
  document.addEventListener('pointerdown', hide, true);
  document.addEventListener('keydown', hide, true);
  document.addEventListener('scroll', hide, true);
  window.addEventListener('resize', hide);
  window.addEventListener('blur', hide);
}

export function mountShortcuts() {
  mountShortcutTooltip();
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
