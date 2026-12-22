// Runs in every document of the hidden browser, in a world of its own that the page cannot see.
(() => {
  if (globalThis.rs) return;
  const numbers = new WeakMap(), elements = new Map();
  const rs = (globalThis.rs = { next: 1 });
  const tell = (what) => globalThis.rsTell?.(JSON.stringify(what));
  const squash = (text, most) => {
    text = (text || '').replace(/\s+/g, ' ').trim();
    return text.length > most ? text.slice(0, most) + '…' : text;
  };
  const ACTS =
    'a[href],button,input,select,textarea,summary,[contenteditable=""],[contenteditable=true],[role=button],[role=link],[role=checkbox],[role=radio],[role=switch],[role=tab],[role=menuitem],[role=option],[role=combobox],[role=textbox]';
  const shown = (el) => !el.checkVisibility || el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  const inner = (el) => el.innerText ?? el.textContent;

  const kind = (el) => {
    const role = el.getAttribute('role'), tag = el.localName;
    if (role) return role;
    if (tag === 'a') return 'link';
    if (tag === 'summary') return 'button';
    if (tag === 'select') return 'list';
    if (tag === 'textarea' || el.isContentEditable) return 'text box';
    if (tag !== 'input') return tag;
    if (/^(button|submit|reset|image)$/.test(el.type)) return 'button';
    if (/^(checkbox|radio)$/.test(el.type)) return el.type;
    return /^(text|search)$/.test(el.type) ? 'text box' : el.type + ' box';
  };
  const label = (el) => {
    const by = (el.getAttribute('aria-labelledby') || '').split(/\s+/).map((id) => id && inner(el.getRootNode().getElementById?.(id) || {})).join(' ');
    const field = /^(input|select|textarea)$/.test(el.localName);
    return squash(
      el.getAttribute('aria-label') || by.trim() || (el.labels?.length && inner(el.labels[0])) || (!field && inner(el).trim()) ||
        (field && kind(el) === 'button' && (el.value || el.alt || el.type)) || el.placeholder || el.title || el.querySelector?.('[alt]')?.alt || el.name || el.id, 120);
  };
  const describe = (el) => {
    if (!numbers.has(el)) {
      numbers.set(el, rs.next);
      elements.set(rs.next++, new WeakRef(el));
    }
    let text = `[${numbers.get(el)}] ${kind(el)} "${label(el)}"`;
    if (el.localName === 'a') text += ' ' + squash(el.getAttribute('href'), 200);
    if (el.localName === 'select') text += ` = "${squash(el.selectedOptions[0]?.label, 80)}" of ${squash([...el.options].map((o) => o.label.trim()).join(' | '), 400)}`;
    else if (el.type === 'password') text += el.value ? ' = (filled in)' : '';
    else if (/box$/.test(kind(el))) text += ` = "${squash(el.value ?? inner(el), 200)}"`;
    if (el.checked || el.getAttribute('aria-checked') === 'true') text += ' (on)';
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') text += ' (disabled)';
    return text;
  };

  const OWN = /^https?:/;
  // What the page shows, a line for each block and for each element that can be used, with the number of its document's address.
  rs.read = (next) => {
    rs.next = Math.max(rs.next, next);
    const urls = [location.href], lines = [];
    let line = '', of = 0;
    const flush = () => {
      const text = squash(line, 2000);
      if (text) lines.push([of, text]);
      line = '';
    };
    const walk = (node) => {
      if (node.nodeType === 3) line += node.data;
      if (node.nodeType !== 1 || /^(script|style|noscript|template|head)$/.test(node.localName)) return;
      const style = getComputedStyle(node);
      if (style.display !== 'contents' && !shown(node)) return;
      const block = !/^(inline|contents)/.test(style.display);
      if (block) flush();
      if (/^t[dh]$/.test(node.localName) && line) line += ' | ';
      if (/^h[1-6]$/.test(node.localName)) line += '#'.repeat(+node.localName[1]) + ' ';
      if (node.matches(ACTS)) {
        flush();
        lines.push([of, describe(node)]);
        return;
      }
      if (node.localName === 'img' && node.alt) line += ` [picture: ${squash(node.alt, 120)}] `;
      if (/^i?frame$/.test(node.localName)) {
        flush();
        const inside = node.contentDocument, around = of;
        lines.push([of, `Frame ${squash(node.src, 200)}${inside ? ':' : ' of another site, which cannot be read here'}`]);
        if (inside && OWN.test(inside.URL)) of = urls.push(inside.URL) - 1;
        if (inside?.body) walk(inside.body);
        flush();
        of = around;
        return;
      }
      const kids = node.localName === 'slot' && node.assignedNodes().length ? node.assignedNodes() : (node.shadowRoot || node).childNodes;
      for (const kid of kids) walk(kid);
      if (block) flush();
    };
    if (document.body) walk(document.body);
    flush();
    return { title: document.title, urls, lines, next: rs.next };
  };

  const find = (n) => {
    const el = elements.get(n)?.deref();
    return el?.isConnected && el.ownerDocument.defaultView ? el : null;
  };
  // The address of the frame it is in, or of the one around that where it has none of its own.
  const home = (el) => {
    let w = el.ownerDocument.defaultView;
    while (w !== window && !OWN.test(w.location.href)) w = w.parent;
    return w.location.href;
  };
  // Where it is in the window of the page, also from inside a frame.
  const box = (el) => {
    const r = el.getBoundingClientRect(), at = { x: r.x, y: r.y, w: r.width, h: r.height };
    for (let w = el.ownerDocument.defaultView; w !== window && w?.frameElement; w = w.parent) {
      const f = w.frameElement, b = f.getBoundingClientRect();
      at.x += b.x + f.clientLeft;
      at.y += b.y + f.clientTop;
    }
    return at;
  };
  rs.what = (n) => {
    const el = find(n);
    return el && { kind: kind(el), label: label(el), url: home(el), ...box(el) };
  };
  // Bring it into view, and say whether something lies over it.
  rs.aim = (n) => {
    const el = find(n);
    if (!el) return null;
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const at = box(el), own = el.getBoundingClientRect(), root = el.getRootNode();
    const top = root.elementFromPoint?.(own.x + own.width / 2, own.y + own.height / 2);
    const over = top && top !== el && !el.contains(top) && !top.contains(el) && ![...(el.labels || [])].some((l) => l.contains(top));
    return { kind: kind(el), label: label(el), url: home(el), disabled: !!el.disabled, over: over ? squash(inner(top) || top.localName, 80) || top.localName : '', ...at };
  };
  const set = (el, change) => {
    change();
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  // Ready to be typed in, with what it holds selected; 'done' where there is nothing to type.
  rs.fill = (n, text) => {
    const el = find(n);
    if (!el) return 'gone';
    if (el.disabled || el.readOnly) return 'locked';
    el.focus();
    if (/^(date|time|datetime-local|month|week|color|range)$/.test(el.type)) {
      set(el, () => (el.value = text));
      return el.value === text ? 'done' : 'refused';
    }
    if (el.select && el.localName !== 'select') el.select();
    else if (el.isContentEditable) el.ownerDocument.getSelection().selectAllChildren(el);
    else return 'untypable';
    return 'ready';
  };
  rs.choose = (n, wanted) => {
    const el = find(n);
    if (!el) return 'gone';
    if (el.localName !== 'select') return 'untypable';
    const same = (text) => text.trim().toLowerCase() === wanted.trim().toLowerCase();
    const at = [...el.options].findIndex((o) => same(o.label) || same(o.value));
    if (at < 0) return 'refused';
    set(el, () => (el.selectedIndex = at));
    return 'done';
  };
  // For one with no size of its own, such as a box drawn by its label.
  rs.press = (n) => find(n)?.click();
  // For the user's own copy: what is selected, in a field too.
  rs.selected = () => {
    const el = document.activeElement;
    try {
      if (el?.type !== 'password' && el?.selectionStart != null) return el.value.slice(el.selectionStart, el.selectionEnd);
    } catch {}
    return String(getSelection());
  };

  // The browser draws the list of a <select> in a window of its own, which nobody sees: the suite draws it.
  const MOST = 10000;
  let list = null;
  const open = (e) => {
    const el = e.isTrusted && e.composedPath()[0]?.closest?.('select');
    if (!el || el.multiple || el.size > 1 || el.disabled) return;
    if (e.type === 'keydown' && !(e.key === ' ' || e.key === 'Enter' || ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && (e.altKey || /Mac/.test(navigator.platform))))) return;
    e.preventDefault();
    el.focus();
    list = el;
    const at = box(el);
    tell({ list: { options: [...el.options].slice(0, MOST).map((o) => ({ label: squash(o.label, 200), off: o.disabled || !!o.parentElement.disabled })), selected: el.selectedIndex, ...at } });
  };
  rs.pick = (at) => list && set(list, () => (list.selectedIndex = at));
  addEventListener('mousedown', (e) => e.button === 0 && open(e), true);
  addEventListener('keydown', open, true);

  if (window === top)
    addEventListener('DOMContentLoaded', () => {
      let title = document.title;
      const look = () => title !== document.title && tell({ title: (title = document.title) });
      if (document.head) new MutationObserver(look).observe(document.head, { childList: true, subtree: true, characterData: true });
    });

  let cursor = '';
  addEventListener('mousemove', (e) => {
    if (!e.isTrusted) return;
    const at = e.composedPath()[0], now = at?.nodeType === 1 ? getComputedStyle(at).cursor : '';
    if (now !== cursor) tell({ cursor: (cursor = now) });
  }, { capture: true, passive: true });
})();
