(el) => {
  // What the device needs to know about one control before it acts on it, read from the
  // page itself. Run through the browser's evaluate call with the control as its target.
  //
  // Everything of a document, a form or an element around the control is read with the
  // browser's own getters: the name of an element takes the place of a document's property
  // (`<img name=baseURI>`), and that of a field the place of its form's.
  const getter = (kind, name) => {
    const read = Object.getOwnPropertyDescriptor(kind.prototype, name).get;
    return (n) => read.call(n);
  };
  const caller = (kind, name) => {
    const call = kind.prototype[name];
    return (n, ...given) => call.apply(n, given);
  };
  const parentOf = getter(Node, 'parentElement');
  const documentOf = getter(Node, 'ownerDocument');
  const connected = getter(Node, 'isConnected');
  const contains = caller(Node, 'contains');
  const viewOf = getter(Document, 'defaultView');
  const rootOf = getter(Document, 'documentElement');
  const attribute = caller(Element, 'getAttribute');
  const boxOf = caller(Element, 'getBoundingClientRect');
  const rectsOf = caller(Element, 'getClientRects');
  const matches = caller(Element, 'matches');
  const within = caller(Element, 'querySelector');
  const nameOf = getter(Element, 'localName');
  const isHtml = (n) => getter(Element, 'namespaceURI')(n) === 'http://www.w3.org/1999/xhtml';
  // (An element inside a drawing that is only called `button` is none.)
  const tagOf = (n) => (isHtml(n) ? '' : 'other:') + nameOf(n);
  const at = caller(Document, 'elementFromPoint');
  const styleOf = (n) => viewOf(documentOf(n)).getComputedStyle(n);
  // Why a person could not see `n`, or '' if they could.
  const unseen = (n) => {
    if (!connected(n) || rectsOf(n).length === 0) return 'not drawn';
    if (styleOf(n).visibility !== 'visible') return 'made invisible';
    for (let a = n; a; a = parentOf(a)) {
      const s = styleOf(a);
      if (parseFloat(s.opacity) < 0.1) return 'transparent';
      if (a !== n && s.overflow !== 'visible') {
        const box = boxOf(a);
        if (box.width < 2 || box.height < 2) return 'clipped away';
      }
    }
    const box = boxOf(n);
    if (box.width < 2 || box.height < 2) return 'too small to see';
    const view = viewOf(documentOf(n));
    const root = rootOf(documentOf(n));
    const left = box.left + view.scrollX;
    const top = box.top + view.scrollY;
    const wide = Math.max(root.scrollWidth, view.innerWidth);
    const tall = Math.max(root.scrollHeight, view.innerHeight);
    if (left + box.width <= 0 || top + box.height <= 0 || left >= wide || top >= tall) return 'off the page';
    return '';
  };
  // What lies under the middle of `n`, where a click on it goes: of the whole of it, and of
  // the part that is in the window, for one that is larger than that.
  const under = (n) => {
    const box = boxOf(n);
    const middle = (from, to) => (from + to) / 2;
    return [
      at(document, middle(box.left, box.right), middle(box.top, box.bottom)),
      at(document, middle(Math.max(box.left, 0), Math.min(box.right, window.innerWidth)), middle(Math.max(box.top, 0), Math.min(box.bottom, window.innerHeight))),
    ];
  };
  const tag = tagOf(el);
  const type = typeof el.type === 'string' ? el.type.toLowerCase() : '';
  const box = tag === 'input' && (type === 'checkbox' || type === 'radio');
  const labels = el.labels ? Array.from(el.labels) : [];
  // The windows from the control's own up to the page's, whose own is the one name that a page
  // cannot give to another. (A `parent` can be anything, itself too.)
  const around = [window];
  while (around[around.length - 1] !== window.top) {
    if (around.length > 100) return null;
    around.push(around[around.length - 1].parent);
  }
  const why = (() => {
    // A frame hides whatever its own element hides, and a frame of another site cannot be
    // looked at from inside it.
    for (const w of around.slice(0, -1)) {
      let frame = null;
      try { frame = w.frameElement; } catch (e) { frame = null; }
      if (!frame) return 'in a frame of another site';
      const hidden = unseen(frame);
      if (hidden) return 'in a frame that is ' + hidden;
    }
    let shown = el;
    let hidden = unseen(el);
    // A restyled tick box is often an invisible input under a drawn label.
    if (hidden && box) {
      const drawn = labels.find((label) => !unseen(label));
      if (drawn) { shown = drawn; hidden = ''; }
    }
    if (hidden) return hidden;
    shown.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const tops = under(shown);
    if (tops.includes(null)) return 'outside the window';
    const own = (top) => top === el || contains(el, top) || (tagOf(top) === 'label' && contains(top, el))
      || labels.some((label) => label === top || contains(label, top));
    return tops.every(own) ? '' : 'covered by something else';
  })();
  // Whether a click on this control is a click on a plain button, link or tick box and on
  // nothing else. A label inside a button, a button inside a group that only calls itself
  // one, or a text inside another button's label sets off the other one.
  const plain = (() => {
    const DOES = 'a, area, audio, button, embed, iframe, input, label, object, option, select, summary, textarea, video';
    const kind = tag === 'button' || (tag === 'a' && attribute(el, 'href') !== null) || box
      || (tag === 'input' && ['submit', 'image', 'button', 'reset'].includes(type));
    if (!kind || within(el, DOES)) return false;
    return under(el).every((does) => {
      while (does && !(matches(does, DOES) && (isHtml(does) || nameOf(does) === 'a'))) does = parentOf(does);
      return does === el || (box && labels.includes(does));
    });
  })();
  // Forms are counted document by document, so a form is named by its frame as well:
  // '#1' is the page's second form, '0/2#0' the first form of the third frame inside the
  // page's first frame.
  const frames = [];
  for (let n = 0; n + 1 < around.length; n++) {
    let index = -1;
    const beside = around[n + 1].frames;
    for (let i = 0; i < Math.min(beside.length, 10000); i++) if (beside[i] === around[n]) index = i;
    frames.unshift(index);
  }
  const form = el.form || null;
  const place = form ? Array.from(getter(Document, 'forms')(document)).indexOf(form) : -1;
  // (A form that is none of the document's cannot be told from another such.)
  if (form && place < 0) return null;
  const address = (given) => {
    try { return new URL(given, getter(Node, 'baseURI')(document)).href; } catch (e) { return 'invalid:'; }
  };
  // (A form without an address goes to its document's own.)
  const posts = (given) => (given ? address(given) : getter(Document, 'URL')(document));
  // Where pressing this control sends its form, or goes to: a button may name an address and
  // a method of its own in the place of the form's.
  const submits = form !== null && ((tag === 'button' && type === 'submit') || (tag === 'input' && (type === 'submit' || type === 'image')));
  const ownMethod = submits && attribute(el, 'formmethod') !== null;
  const method = ownMethod ? el.formMethod : form ? getter(HTMLFormElement, 'method')(form) : '';
  let sends = '';
  let names = false;
  if (submits && method !== 'dialog') {
    const own = attribute(el, 'formaction');
    names = !!own;
    sends = posts(own === null ? attribute(form, 'action') : own);
  } else if (tag === 'a' && attribute(el, 'href') !== null) {
    names = true;
    sends = address(attribute(el, 'href'));
  }
  // What a person can read as this control's label: the drawn text of its labels or of what
  // names it, or its own name or hint where that text is drawn beside it or in it.
  const flat = (text) => text.replace(/\s+/g, ' ').trim();
  const htmlOnly = (n) => n instanceof HTMLElement;
  const label = (() => {
    const textOf = (n) => (unseen(n) ? '' : getter(HTMLElement, 'innerText')(n));
    const drawn = flat(labels.filter(htmlOnly).map(textOf).join(' '));
    if (drawn) return drawn.slice(0, 300);
    const byId = caller(Document, 'getElementById');
    const names = (attribute(el, 'aria-labelledby') || '').split(/\s+/).filter(Boolean);
    const named = flat(names.map((id) => byId(document, id)).filter((n) => n && htmlOnly(n)).map(textOf).join(' '));
    if (named) return named.slice(0, 300);
    const told = flat(attribute(el, 'aria-label') || attribute(el, 'title') || '');
    for (let a = parentOf(el), up = 0; told && a && up < 3 && htmlOnly(a); a = parentOf(a), up++) {
      const beside = flat(textOf(a));
      if (beside.length > 400) break;
      if (beside.toLowerCase().includes(told.toLowerCase())) return told.slice(0, 300);
    }
    return flat(attribute(el, 'placeholder') || '').slice(0, 300);
  })();
  // The titles before this control, the nearest first, and the text right before it: headings, the
  // names of the groups of fields it is in, and lines that are drawn as a title. A line is no title
  // where it is the label of one control: where just one stands between it and the next text (this one, at first, unless another follows it at once).
  const { titles, beside, all_titles } = (() => {
    const textIn = getter(Node, 'textContent');
    const typeOf = getter(Node, 'nodeType');
    const closest = caller(Element, 'closest');
    const HEADING = 'h1, h2, h3, h4, h5, h6, [role=heading]';
    const HOLDS = 'fieldset, form, article, dialog, details, [role=group], [role=region], [role=form], [role=dialog], [role=article], [role=tabpanel]';
    const NO_LINE = `${HEADING}, legend, label, button, a, select, option, script, style, noscript, template, textarea, [role=button], [aria-hidden=true]`;
    const FIELD = 'input, select, textarea, [role=textbox], [role=combobox], [contenteditable=true]';
    const isHeading = (n) => matches(n, HEADING) && ['', 'heading'].includes((attribute(n, 'role') || '').toLowerCase());
    // (Another part of a page: what is in it is no title of what stands outside.)
    const open = (n) => {
      for (let a = parentOf(n); a; a = parentOf(a)) if (matches(a, HOLDS)) return contains(a, el);
      return true;
    };
    const told = (n) => !closest(n, '[aria-hidden=true]') && rectsOf(n).length > 0 && styleOf(n).visibility === 'visible';
    // (Of a control in a tree of its own, or in a frame, the page around it is not looked at.)
    const root = caller(Node, 'getRootNode')(el);
    const every = Array.from(caller(root === document ? Document : DocumentFragment, 'querySelectorAll')(root, '*'));
    const found = [];
    const add = (n, text, rank, more) => {
      const words = flat(text).slice(0, 200);
      if (words) found.push({ at: every.indexOf(n), text: words, rank, holds: null, open: true, heading: false, seen: !unseen(n), told: told(n), ...more });
    };
    const groups = [];
    for (let a = parentOf(el); a; a = parentOf(a)) {
      const name = matches(a, HOLDS + ', section') ? attribute(a, 'aria-label') : null;
      if (name) groups.push([a, name]);
    }
    const walker = caller(Document, 'createTreeWalker')(document, rootOf(document), 5);
    walker.currentNode = el;
    const body = getter(Document, 'body')(document);
    const usual = (body && parseFloat(styleOf(body).fontSize)) || 16;
    // Whether another field follows this one with no text in between: then the line over this one is no
    // label of its own.
    const followed = (() => {
      walker.currentNode = el;
      for (let next = walker.nextNode(), steps = 0; next && steps < 50; next = walker.nextNode(), steps++) {
        if (contains(el, next)) continue;
        if (typeOf(next) !== 3) { if (matches(next, FIELD)) return true; } else if (/[\p{L}\p{N}]/u.test(textIn(next))) return false;
      }
      return false;
    })();
    walker.currentNode = el;
    let near = '';
    let first = true;
    let fields = 1;
    let whole = window === window.top;
    let left = 5000;
    let n = walker.previousNode();
    for (; n && left > 0 && found.length < 40; n = walker.previousNode(), left--) {
      if (typeOf(n) === 3) {
        const line = flat(textIn(n));
        const own = parentOf(n);
        if (!own || !/[\p{L}\p{N}]/u.test(line) || closest(own, 'script, style, noscript, template, option')) continue;
        const between = fields;
        fields = 0;
        let block = own;
        while (parentOf(block) && styleOf(block).display.startsWith('inline')) block = parentOf(block);
        const text = flat(textIn(block));
        const beside = flat(textIn(own));
        if (first && between === 1 && beside.length <= 60) near = beside;
        const label_alone = between === 1 && !(first && followed);
        first = false;
        if (label_alone || text.length > 90 || closest(own, NO_LINE)) continue;
        // (A line of its own, but for a mark.)
        if (text.replace(line, '').replace(/[\s:*.()\d-]/g, '') !== '') continue;
        const style = styleOf(own);
        const size = parseFloat(style.fontSize) || 16;
        if ((parseInt(style.fontWeight, 10) || 400) < 600 && size < usual * 1.2) continue;
        add(own, line, 7 + Math.max(0, 60 - size) / 100, { open: open(own) });
        continue;
      }
      if (n.shadowRoot) whole = false;
      if (matches(n, FIELD) && !(nameOf(n) === 'input' && n.type === 'hidden')) fields++;
      if (isHeading(n)) {
        const level = parseInt(attribute(n, 'aria-level') || nameOf(n).slice(1), 10) || 2;
        add(n, attribute(n, 'aria-label') || textIn(n), level, { heading: true, open: open(n) });
      } else if (nameOf(n) === 'legend') {
        const group = parentOf(n);
        const holds = !!group && contains(group, el);
        add(n, textIn(n), 6.5, { holds, open: holds });
      } else if ((nameOf(n) === 'button' && attribute(n, 'aria-expanded') === 'true') || nameOf(n) === 'summary') {
        if (!closest(n, HEADING)) add(n, textIn(n), 7, { open: nameOf(n) === 'summary' ? contains(parentOf(n) || n, el) : open(n) });
      }
    }
    for (const [group, name] of groups) add(group, name, 6.5, { holds: true, told: true });
    return { titles: found, beside: near, all_titles: whole && !n && root === document };
  })();
  return {
    tag,
    type,
    autocomplete: (attribute(el, 'autocomplete') || '').toLowerCase(),
    name: attribute(el, 'name') || '',
    id: attribute(el, 'id') || '',
    readonly: el.readOnly === true,
    disabled: el.disabled === true,
    form: form ? frames.join('/') + '#' + place : '',
    action: form ? posts(attribute(form, 'action')) : '',
    sends,
    // The address is the control's own and not the form's.
    names,
    // The press would put what is in the form into an address, by a method the button or the
    // form names. (A form that names none mostly has a script to send it.)
    bares: submits && method === 'get' && (ownMethod || !!attribute(form, 'method')),
    plain,
    origin: location.origin,
    visible: why === '',
    why,
    label,
    beside,
    titles,
    all_titles,
  };
}
