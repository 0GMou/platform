// What a person does in a page, for browser.rs. Each function looks for something and uses it at once, because the
// page can be drawn again at any moment. It gives what is missing to do it, or nothing if it has been done.

globalThis.person = (() => {
  // What the page is still waiting for. Until it arrives, what is seen is what there was before pressing.
  let asked = 0;
  const counted = (work) => async function (...given) {
    asked += 1;
    try {
      return await work.apply(this, given);
    } finally {
      asked -= 1;
    }
  };
  globalThis.fetch = counted(fetch);
  Response.prototype.json = counted(Response.prototype.json);

  // The browser has a single clipboard for all its windows, so what each page writes is kept here.
  let copied = "";
  const clipboard = navigator.clipboard;
  const copy = clipboard?.writeText.bind(clipboard);
  if (copy) {
    clipboard.writeText = (text) => {
      copied = text;
      return copy(text);
    };
  }

  // What is only done now and then, or after waiting for too long, is done here every second.
  const LONG = 10_000;
  const later = globalThis.setTimeout;
  globalThis.setTimeout = (work, wait = 0, ...given) => later(work, wait < LONG ? wait : 1000, ...given);

  // Marks around a text that begins at the right, and spaces, which nobody sees.
  const clean = (text) => (text ?? "").replace(/[\u2066-\u2069]/g, "").replace(/\s+/g, " ").trim();
  const isSeen = (element) => element.checkVisibility({ visibilityProperty: true });
  const all = (selector, inside) => [...inside.querySelectorAll(selector)].filter(isSeen);
  // Nothing under a dialog can be used.
  const front = () => [...document.querySelectorAll("dialog[open]")].at(-1) ?? document.body;

  // Its words and the descriptions of its images.
  const wordsOf = (element) => {
    const parts = document.createTreeWalker(element, NodeFilter.SHOW_ALL);
    const words = [];
    while (parts.nextNode()) words.push(parts.currentNode.nodeType === Node.TEXT_NODE ? parts.currentNode.data : (parts.currentNode.alt ?? ""));
    return words.join("");
  };
  const labelsOf = (element) => [...(element.labels ?? [])].map(wordsOf).join(" ");
  const nameOf = (element) => clean(element.getAttribute("aria-label") || labelsOf(element) || (element.matches("select") ? "" : wordsOf(element)) || element.title);

  const KINDS = {
    button: "button, a[href], summary",
    choice: "input[type=radio], input[type=checkbox]",
    field: "input:not([type=radio], [type=checkbox]), textarea",
    list: "select",
  };

  // The piece of the screen that says something, which is the smallest one.
  const PIECES = ".card, .line, .choice, .toast, .top, tr, li, details, section, dialog, nav, aside";
  function piece(said) {
    const place = front();
    // The menu says some of the names of the screen.
    for (const part of [place.querySelector("main"), place].filter(Boolean)) {
      const pieces = all(PIECES, part).filter((element) => says(element, said));
      if (pieces.length) return pieces.find((element) => !pieces.some((other) => other !== element && element.contains(other)));
    }
    return undefined;
  }

  // It is one of several texts, and each one can have any value in its gaps.
  const escaped = (text) => text.split(/\{\w+\}/).map((part) => RegExp.escape(clean(part))).join("\\s*.*?\\s*");
  const asPattern = (said, before, after) => new RegExp(`${before}(?:${said.map(escaped).join("|")})${after}`, "u");
  const says = (element, said) => asPattern(said, "", "").test(clean(element.innerText));

  // The first one that is called exactly like that or, without any and unless it has to be the whole name, the
  // first one that begins like that or has it.
  function find(kind, { name, whole, within }) {
    const place = within ? piece(within) : front();
    if (!place) return { lack: "its place is not there" };
    const found = all(KINDS[kind], place).map((element) => [element, nameOf(element)]);
    const patterns = [asPattern(name, "^", "$"), ...(whole ? [] : [asPattern(name, "^", ""), asPattern(name, "", "")])];
    for (const pattern of patterns) {
      const one = found.find(([, own]) => pattern.test(own));
      if (one) return { element: one[0] };
    }
    return { lack: `there are only: ${found.map(([, own]) => own).join(" | ")}` };
  }

  // What keeps a person from using it.
  function obstacle(element) {
    if (element.closest("form")?.ariaBusy === "true") return "the form is busy";
    if (element.disabled) return "it is disabled";
    const target = element.matches("input[type=radio], input[type=checkbox]") ? (element.closest("label") ?? element) : element;
    if (!isReached(target)) {
      target.scrollIntoView({ block: "center", behavior: "instant" });
      if (!isReached(target)) return `it is under ${over(target)?.outerHTML.slice(0, 200)}`;
    }
    return null;
  }

  // One that takes several lines has nothing in the middle of all of them.
  function middle(element) {
    const { left, top, width, height } = [...element.getClientRects()].find((box) => box.width && box.height) ?? element.getBoundingClientRect();
    return [left + width / 2, top + height / 2];
  }
  const over = (element) => document.elementFromPoint(...middle(element));
  function isReached(element) {
    const top = over(element);
    return top !== null && (element.contains(top) || top.contains(element));
  }

  const using = (kind, asked, work) => {
    const { element, lack } = find(kind, asked);
    const missing = lack ?? obstacle(element) ?? null;
    if (missing) return missing;
    return work(element) ?? null;
  };

  const press = (asked) =>
    using("button", asked, (element) => {
      element.focus({ preventScroll: true });
      element.click();
    });

  const mark = ({ marked = true, ...asked }) =>
    using("choice", asked, (element) => {
      element.focus({ preventScroll: true });
      if (element.checked !== marked) element.click();
    });

  const write = ({ text, ...asked }) =>
    using("field", asked, (element) => {
      element.focus({ preventScroll: true });
      element.select();
      document.execCommand(text ? "insertText" : "delete", false, text);
    });

  const choose = ({ option, ...asked }) =>
    using("list", asked, (element) => {
      const known = [...element.options];
      const pattern = asPattern(option, "^", "$");
      const one = known.find((other) => pattern.test(clean(other.textContent)));
      if (!one) return `its options are: ${known.map((other) => clean(other.textContent)).join(" | ")}`;
      element.focus({ preventScroll: true });
      element.value = one.value;
      for (const name of ["input", "change"]) element.dispatchEvent(new Event(name, { bubbles: true }));
    });

  // Whether it is seen anywhere on the page, or in a piece of it.
  function has({ said, within }) {
    const place = within ? piece(within) : document.body;
    return Boolean(place) && says(place, said);
  }
  const sees = (asked) => (has(asked) ? null : "it is not seen");
  const misses = (asked) => (has(asked) ? "it is seen" : null);

  // Texts that no person should see. What a certification or a program has written can be anything.
  const OF_OTHERS = ".text, pre, code, bdi, title, input, textarea, .spoken, .address";
  const WRONG = /\bundefined\b|\bNaN\b|\[object |\{\w+\}|\bnull\b|Invalid Date/;
  function faults() {
    const found = [];
    if (!document.body || isClosing()) return found;
    const own = new RegExp(`^(${person.prefixes.join("|")})\\.[a-z][a-z0-9.-]*$`);
    const look = (text, element) => {
      if (WRONG.test(text) || own.test(clean(text))) found.push(`it says "${clean(text)}" in ${element.outerHTML.slice(0, 200)}`);
    };
    const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const { data, parentElement } = texts.currentNode;
      if (!parentElement.closest(OF_OTHERS)) look(data, parentElement);
    }
    for (const element of document.querySelectorAll("[aria-label], [title], [placeholder]")) {
      if (element.closest(OF_OTHERS) !== null && !element.matches("input")) continue;
      for (const name of ["aria-label", "title", "placeholder"]) if (element.hasAttribute(name)) look(element.getAttribute(name), element);
    }
    for (const element of all(Object.values(KINDS).join(), document.body)) {
      if (!nameOf(element) && !element.closest(".text")) found.push(`it has no name: ${element.outerHTML.slice(0, 200)}`);
    }
    const ids = [...document.querySelectorAll("[id^='ui:']")].map(({ id }) => id);
    for (const id of new Set(ids.filter((one, index) => ids.indexOf(one) !== index))) found.push(`there are two ${id}`);
    return found;
  }

  // One that has been closed goes away a moment later.
  const isClosing = () => document.querySelector("dialog:not([open])") !== null;

  // Whether the screen that was asked for is not there yet.
  function isOnItsWay() {
    const main = document.querySelector("main");
    return asked > 0 || isClosing() || document.readyState !== "complete" || !main?.childElementCount || main.ariaBusy === "true";
  }

  // Milliseconds that the page waits by itself until it can do something, and between two looks, which are longer
  // each time: looking at all of the page is work too.
  const TURN = 500;
  const PAUSE = 10;

  // Does one of the things of below as soon as it can. It gives what is wrong in the page, and what was missing
  // to do it if it has not been done yet.
  async function act(name, values) {
    const start = performance.now();
    for (let pause = PAUSE; ; pause *= 1.5) {
      const isEarly = name !== "meanwhile" && isOnItsWay();
      const found = isEarly ? [] : faults();
      const lack = isEarly ? "the screen is on its way" : ACTS[name](values);
      if (!lack || found.length || performance.now() - start > TURN) return [found, lack];
      await new Promise((resolve) => later(resolve, pause));
    }
  }

  // As with a link of the page.
  function go(path) {
    const link = Object.assign(document.createElement("a"), { href: path });
    document.body.append(link);
    link.click();
    link.remove();
    return null;
  }

  const finds = (condition) => (condition() ? null : "it is not so");

  const ACTS = { press, mark, write, choose, sees, meanwhile: sees, misses, go, finds, rest: () => null };
  return { act, copied: () => copied, text: () => clean(front().innerText), path: () => location.pathname + location.hash };
})();
