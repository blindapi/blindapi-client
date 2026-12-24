async (el, text) => {
  // Puts `text` into one control in the place of what it holds, and answers 'written', or what
  // was wrong as a sentence of the device's own. Run through the browser's evaluate call with
  // the control that was looked at as its target.
  //
  // It is that control that is written to, whatever has the focus: a page, and a frame of another
  // site in it, can take the focus at any moment, and what a keyboard types goes there. So a text
  // goes in within the control's own document and without a pause.
  const LOCKED = 'The control cannot be changed.';
  const GONE = 'The control is no longer on the page.';
  const NOT_TAKEN = 'The control did not take the value.';
  const NO_TEXT = ['button', 'checkbox', 'file', 'hidden', 'image', 'radio', 'reset', 'submit'];
  const PICKED = ['color', 'date', 'datetime-local', 'month', 'range', 'time', 'week'];

  const box = el.localName === 'input' || el.localName === 'textarea';
  const kind = () => (el.localName === 'input' ? el.type : '');
  let type = kind();
  const wrong = () => {
    if (!el.isConnected || el.ownerDocument !== document) return GONE;
    const open = box ? !el.readOnly && !el.matches(':disabled') && !NO_TEXT.includes(type) : el.isContentEditable;
    return open ? '' : LOCKED;
  };
  if (wrong()) return wrong();
  if (type === 'number' || PICKED.includes(type)) text = text.trim();
  if (type === 'number' && isNaN(Number(text))) return NOT_TAKEN;

  // The browser's own: a page's framework may have put its own way to a field's value before it, and
  // the name of an element takes the place of a document's call.
  const own = (name, ...given) => Document.prototype[name].apply(document, given);
  const value = Object.getOwnPropertyDescriptor((el.localName === 'textarea' ? HTMLTextAreaElement : HTMLInputElement).prototype, 'value');
  const holds = () => (box ? value.get.call(el) : el.textContent);

  // What the control held at the start, and once it had the focus, where a mask may show its blanks.
  const before = [holds()];

  // Text that can be edited has the focus as a whole.
  let host = el;
  while (!box && host.parentElement && host.parentElement.isContentEditable) host = host.parentElement;
  const active = () => host.getRootNode().activeElement === host;
  host.focus();
  // (Where a frame or another window has the focus, Firefox takes it from there first, and gives it to the
  // element the second time.)
  if (!active()) host.focus();
  // (A field may become one for a password only then.)
  const secret = [type, (type = kind())].includes('password');
  if (wrong()) return wrong();
  // (One that hides as it gets the focus stands in for another, which is there to be looked at now.)
  if (!el.getClientRects().length) return LOCKED;
  // One behind a dialog is not to be used. Else another may have taken the focus, which is no matter here.
  const dialogs = Array.from(document.querySelectorAll('dialog:modal'));
  if (!active() && (el.closest('[inert]') || (dialogs.length && !dialogs.some((one) => one.contains(el))))) return LOCKED;

  before.push(holds());
  // The boxes after it, for a page that hands a code on to them, each with what it held.
  const next = Array.from(type ? el.getRootNode().querySelectorAll('input') : [])
    .filter((one) => one.type !== 'hidden' && el.compareDocumentPosition(one) & Node.DOCUMENT_POSITION_FOLLOWING)
    .map((one) => [one, value.get.call(one)]);
  if (box) el.select();
  else getSelection().selectAllChildren(el);
  const event = (kind, given) => el.dispatchEvent(new InputEvent(kind, { bubbles: true, composed: true, inputType: text ? 'insertText' : 'deleteContentBackward', data: text || null, ...given }));
  // Before a person's text goes in, the page is asked, and where it says no it may write the text itself.
  // WebKit asks here as well, the others only where it is typed.
  const asked = () => {
    if (navigator.vendor.startsWith('Apple')) return true;
    if (!event('beforeinput', { cancelable: true })) return false;
    if (!text || !('TextEvent' in window)) return true;
    const older = own('createEvent', 'TextEvent');
    older.initTextEvent('textInput', true, true, window, text);
    return el.dispatchEvent(older);
  };
  const typed = () => {
    if (PICKED.includes(type)) return false;
    if (!asked()) return true;
    if (!active()) return false;
    try {
      return own('execCommand', text ? 'insertText' : 'delete', false, text);
    } catch (e) {
      // (A document that is not HTML has no such command.)
      return false;
    }
  };
  if (!typed()) {
    if (wrong()) return wrong();
    if (!box) return NOT_TAKEN;
    value.set.call(el, el.maxLength >= 0 ? text.slice(0, el.maxLength) : text);
    if (PICKED.includes(type)) el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
    else event('input');
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  // A page may show a text in its own way, and nobody can know all of them. So what stands there counts as
  // written unless it shows that the text did not arrive. A password has to be there word for word.
  const exact = secret || /password|cc-csc/i.test(el.getAttribute('autocomplete') ?? '');
  // (The dots of a number that the page keeps covered count as its digits.)
  const signs = (words) => words.toLowerCase().replace(/[^\p{L}\p{N}\u2022\u25cf*]/gu, '');
  // (An amount may lose the zeros at its end, or gain them.)
  const bare = (words) => signs(words.replace(/^([^.]*\.)(?:00?|(\d)0)$/, '$1$2'));
  const all = bare(text);
  // Only a part: the start of the text, less than half of it in the same order, or a mask with blanks left.
  const cut = (has) => {
    let at = 0;
    const ordered = () => [...signs(has)].every((sign) => (at = all.indexOf(sign, at) + 1));
    return signs(has).length < all.length && (all.startsWith(signs(has)) || has.includes('_') || (signs(has).length * 2 < all.length && ordered()));
  };
  // The same as before is the text if it is made of the same signs. Those of a long number may be in another
  // order, as in a date, and it may have its country's before it or not.
  const alike = (has) => {
    const [short, long] = [bare(has), all].sort((a, b) => a.length - b.length);
    const sorted = (words) => [...words].sort().join('');
    return short === long || ([short, long].every((one) => /^\d{7,}$/.test(one)) && (long.endsWith(short) || sorted(short) === sorted(long)));
  };
  // A field of the browser's own for a date or a time keeps its value in one form, and may write it shorter
  // than it was given (no seconds where they are none): it holds what it was given or nothing. (Only the
  // seconds go, and only where they are nought: `09:00` stays `09:00`.)
  const timeless = (words) => words.replace(/(\d\d:\d\d):00(\.0+)?$/, '$1');
  const there = () => {
    const now = holds();
    if (now === text) return true;
    if (PICKED.includes(type)) return now !== '' && timeless(now) === timeless(text);
    if (exact || now === '') return false;
    if (before.includes(now) && !alike(now)) return false;
    // What this text has put into the next boxes counts, and never what was there: one sign of a code in each,
    // or a number in parts.
    const parts = [now, ...next.filter(([one, had]) => value.get.call(one) !== had).map(([one]) => value.get.call(one))].map(signs);
    const handed = parts.join('') === signs(text) && (/^\d+$/.test(signs(text)) || parts.every((part) => part.length === 1));
    return !cut(now) || handed;
  };
  // It has to come within a second, and to stay.
  const pause = (milliseconds) => new Promise((go) => setTimeout(go, milliseconds));
  for (const end = Date.now() + 1000; el.isConnected && Date.now() < end; await pause(25)) {
    if (!there()) continue;
    await pause(100);
    if (el.isConnected && there()) return 'written';
  }
  return el.isConnected ? NOT_TAKEN : GONE;
}
