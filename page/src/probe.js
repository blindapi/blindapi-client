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
  };
}
