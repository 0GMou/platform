// Creates the elements of the page. Texts are always inserted as text, never as HTML.

import { language, t, written } from "./i18n.js";

export function h(tag, properties, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(properties ?? {})) {
    if (value === undefined || value === null || value === false) continue;
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name in element && typeof value !== "string") element[name] = value;
    else element.setAttribute(name, value === true ? "" : value);
  }
  append(element, children);
  return element;
}

function append(element, children) {
  for (const child of children.flat(Infinity)) {
    if (child !== undefined && child !== null && child !== false) element.append(child);
  }
}

// A short text of a certification, such as a title, among those of the interface.
export function said(text, tongue) {
  return text && h("bdi", written(tongue), text);
}

// The only place that inserts HTML. It always comes from the application, which has already made the
// Markdown of the certification safe. `tongue` is the language of its text.
export function rich(html, tongue) {
  const element = h("div", { class: "text", ...written(tongue) });
  element.innerHTML = html ?? "";
  for (const block of element.querySelectorAll("pre")) copyable(block);
  for (const player of element.querySelectorAll("video, audio")) playable(player);
  for (const image of element.querySelectorAll("img")) whenGone(image, (notice) => image.replaceWith(`${image.alt} `, notice));
  for (const quote of element.querySelectorAll("blockquote[class]")) {
    const kind = quote.className.replace("markdown-alert-", "");
    quote.className = `message ${kind}`;
    quote.prepend(h("strong", written(language), t(`notice.${kind}`)));
  }
  return element;
}

// How a gap without an answer is seen.
export const EMPTY = "…";

// Some browsers do not let a page write there. Then it stays selected to copy it by hand.
function copyable(block) {
  const button = tool("copy", t("copy"), async () => {
    try {
      await navigator.clipboard.writeText(contents(block));
      button.replaceChildren(icon("check"));
      setTimeout(() => button.replaceChildren(icon("copy")), 2000);
    } catch {
      getSelection().selectAllChildren(block);
    }
  });
  const frame = h("div", { class: "copyable" });
  block.replaceWith(frame);
  frame.append(block, button);
}

// As it is seen, also with what is written in its gaps. Of a corrected one, what was right.
function contents(block) {
  const copy = block.cloneNode(true);
  const fields = "input, select";
  const written = [...block.querySelectorAll(fields)].map((field) => field.value || EMPTY);
  copy.querySelectorAll(fields).forEach((field, index) => field.replaceWith(written[index]));
  for (const wrong of copy.querySelectorAll("del")) wrong.remove();
  return copy.textContent.trimEnd();
}

// An attempt shows the files of its own version, which are no longer there after two more. What cannot be shown
// for another reason stays as the browser leaves it.
export function whenGone(shown, work, otherwise = () => {}) {
  shown.addEventListener("error", async () => {
    const found = await fetch(shown.src, { headers: { range: "bytes=0-0" } }).catch(() => null);
    if (found?.status === 404) work(h("span", { class: "message notice", ...written(language) }, t("file.gone")));
    else otherwise();
  });
}

// When the browser does not know its format, the file can still be opened with another program.
function playable(player) {
  for (const track of player.querySelectorAll("track")) {
    track.label = t("player.subtitles");
    track.srclang = player.closest("[lang]")?.lang || language;
    if (player.matches("audio")) player.after(spoken(track.track));
  }
  const name = player.getAttribute("aria-label");
  const download = () => h("a", { class: "button", href: player.src, download: "" }, t("player.download", { name }));
  whenGone(player, (notice) => player.replaceWith(`${name} `, notice), () => player.replaceWith(download()));
}

// A sound has no picture where the browser writes its subtitles.
function spoken(track) {
  const line = h("span", { class: "spoken" });
  track.mode = "hidden";
  track.addEventListener("cuechange", () => {
    line.textContent = [...track.activeCues].map((cue) => cue.getCueAsHTML().textContent).join("\n");
  });
  return line;
}

export const PICTURES = "img, video, audio";

// Its words, and the description of its images, for where there is only room for text.
export function plain(html) {
  const element = rich(html);
  for (const one of element.querySelectorAll(PICTURES)) one.replaceWith(one.getAttribute("alt") ?? one.getAttribute("aria-label") ?? "");
  return element.textContent.trim();
}

export const isPicture = (html) => rich(html).querySelector(PICTURES) !== null;

// What is chosen before doing something, which nobody else knows.
const KEPT = "[data-kept][id]";
const WRITTEN = ":is(input:not([type=checkbox], [type=radio], [type=file]), textarea)[id]";
// Fields in which the learner has written. What is in one of them can be again what it had when it was drawn.
const touched = new WeakSet();
document.addEventListener("input", (event) => touched.add(event.target), true);
// Some programs that fill in forms do not say that they have written.
const isWritten = (field) => touched.has(field) || field.value !== field.defaultValue;

// What an element is called each time that it is drawn. The `name` of some fields is another one each time.
const nameOf = (one) => one.id || one.getAttribute("href") || one.getAttribute("src") || [one.getAttribute("value"), one.getAttribute("aria-label"), one.textContent].join("\n");

// How to find something of an element once it is drawn again. Of those that are called the same, it is the
// one in the same place. With one more or one less nobody knows which one it was, and pressing another one
// could do something else.
function finder(element, one) {
  const name = nameOf(one);
  const alike = () => [...element.querySelectorAll(one.localName)].filter((other) => nameOf(other) === name);
  const before = alike();
  return () => {
    const after = alike();
    return after.length === before.length ? after[before.indexOf(one)] : undefined;
  };
}

// What has begun to play goes on if it is moved as it is to the place of the new one.
function playing(element) {
  const begun = [...element.querySelectorAll("video, audio")].filter((player) => !player.paused || player.currentTime > 0).map((player) => [player, finder(element, player)]);
  return () => {
    for (const [player, find] of begun) {
      const same = find();
      if (!same) continue;
      // The line of its subtitles listens to it.
      const line = player.nextElementSibling;
      if (line?.matches(".spoken")) same.nextElementSibling.replaceWith(line);
      same.replaceWith(player);
    }
  };
}

// Draws again the inside of an element, without losing the place of the keyboard, also inside a text, what
// is written in its fields nor what is playing.
export function redraw(element, ...children) {
  const active = document.activeElement;
  const find = active !== element && element.contains(active) && finder(element, active);
  const { selectionStart: start, selectionEnd: end, selectionDirection: direction } = active;
  const goOn = playing(element);
  const written = [...element.querySelectorAll(WRITTEN)].filter(isWritten);
  const kept = [...element.querySelectorAll(KEPT)].map(({ id, value, checked }) => ({ id, value, checked }));
  element.replaceChildren(...children.flat(Infinity).filter(Boolean));
  for (const { id, value, checked } of kept) {
    const same = document.getElementById(id);
    if (same?.matches(KEPT)) Object.assign(same, { value, checked });
  }
  for (const { id, value } of written) {
    const same = document.getElementById(id);
    if (same?.matches(WRITTEN)) same.value = value;
  }
  goOn();
  if (!find) return;
  const same = find();
  same?.focus({ preventScroll: true });
  if (same && start != null) same.setSelectionRange(start, end, direction);
  // What is gone, or cannot be pressed now, leaves the keyboard at the beginning of the screen, and not at
  // that of the page.
  if (!element.contains(document.activeElement) && element.hasAttribute("tabindex")) element.focus({ preventScroll: true });
}

const CIRCLE = "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18";

const SHAPES = {
  home: "M3 11l9-8 9 8M5 9.5V21h14V9.5M10 21v-6h4v6",
  library: "M6 3h12v18l-6-4-6 4z",
  summary: "M4 4h7v9H4zM14 4h6v5h-6zM14 12h6v8h-6zM4 16h7v4H4z",
  theory: "M4 4h6l2 2 2-2h6v15h-6l-2 2-2-2H4zM12 6v15",
  tests: "M5 3h14v18H5zM9 8h6M9 12h6M9 16h3",
  practice: "M3 4h18v16H3zM7 9l3 3-3 3M13 15h4",
  exam: `${CIRCLE}M12 7v5l3 2`,
  about: `${CIRCLE}M12 11v5M12 7.5v1`,
  progress: "M4 20h16M6 16v-5M12 16V5M18 16V9",
  labs: "M3 4h18v7H3zM3 13h18v7H3zM7 7.5h1M7 16.5h1M11 7.5h6M11 16.5h6",
  connections: "M7 18a4 4 0 0 1-.5-8A6 6 0 0 1 18 9.5a4.3 4.3 0 0 1-.5 8.5z",
  systems: "M12 3l9 5-9 5-9-5zM3 13l9 5 9-5",
  screen: "M3 4h18v12H3zM12 16v4M8 20h8",
  folder: "M3 5h6l2 3h10v11H3z",
  activity: "M3 12h4l3-8 4 16 3-8h4",
  catalog: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
  settings: "M4 6h10M18 6h2M4 12h2M10 12h10M4 18h10M18 18h2M16 4v4M8 10v4M16 16v4",
  language: `${CIRCLE}M3 12h18M12 3c-6 6-6 12 0 18M12 3c6 6 6 12 0 18`,
  bars: "M4 6h16M4 12h16M4 18h16",
  next: "M4 12h15M13 6l6 6-6 6",
  go: "M9 6l6 6-6 6",
  light: "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8M12 2v2M12 20v2M5 5l1.4 1.4M17.6 17.6L19 19M2 12h2M20 12h2M5 19l1.4-1.4M17.6 6.4L19 5",
  dark: "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z",
  copy: "M8 8h13v13H8zM16 8V3H3v13h5",
  network: "M9 3h6v5H9zM3 16h6v5H3zM15 16h6v5h-6zM12 8v4M6 16v-4h12v4",
  points: "M5 21V4h14l-3 4 3 4H5",
  help: `${CIRCLE}M9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.7.3-1 .8-1 1.7M12 16.5v.5`,
  close: "M12 3v9M6.4 6.4a8 8 0 1 0 11.2 0",
  check: "M5 12.5l4.5 4.5L19 7.5",
  cross: "M6 6l12 12M18 6L6 18",
  up: "M12 20V4M6 10l6-6 6 6",
  down: "M12 4v16M6 14l6 6 6-6",
  notice: "M12 5v9M12 17.5v1.5",
  pending: "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14",
  running: "M12 3a9 9 0 1 0 9 9",
};

const SVG = "http://www.w3.org/2000/svg";

export function icon(name) {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", `icon ${name}`);
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", SHAPES[name]);
  svg.append(path);
  return svg;
}

// Drawing of each state, so that it is not only told by its color.
const LAMPS = { good: "check", bad: "cross", notice: "notice", moving: "running" };

export function tag(text, tone = "", image = LAMPS[tone]) {
  return h("span", { class: `tag ${tone}` }, image && icon(image), text);
}

// Only the drawing. What it means is read aloud when nothing next to it says it.
export function lamp(tone, meaning) {
  const properties = meaning && { role: "img", "aria-label": meaning, title: meaning };
  return h("span", { class: `lamp ${tone}`, ...properties }, icon(LAMPS[tone] ?? "pending"));
}

// The picture of a certification, always whole. What it leaves around takes the color of its corner.
export function picture(address) {
  const image = h("img", { class: "picture", src: address, alt: "" });
  image.addEventListener("load", () => {
    if (!image.naturalWidth) return;
    const [width, height] = [16, 9];
    const canvas = h("canvas", { width, height }).getContext("2d");
    canvas.drawImage(image, 0, 0, width, height);
    const [red, green, blue, alpha] = canvas.getImageData(0, 0, 1, 1).data;
    if (alpha === 255) image.style.background = `rgb(${red} ${green} ${blue})`;
  });
  return image;
}

// A piece of a screen, with its name and what can be done with it at the top. `size` says how many
// columns it takes.
export function card({ title, image, side, flush, size = "" }, ...content) {
  const head = title && h("header", {}, image && icon(image), h("h2", {}, title), side && h("div", { class: "row end" }, side));
  return h("section", { class: `card ${flush ? "flush" : ""} ${size}` }, head, content);
}

export function section(title, side, ...content) {
  return h("section", { class: "stack" }, h("div", { class: "row spread" }, h("h2", {}, title), side), content);
}

// With `some`, a list shows as many as there is room for.
export function lines(list, kind = "") {
  return h("ul", { class: `lines ${kind}` }, list.map((item) => h("li", {}, item)));
}

// What a title says, whether it is a text or an element that has it.
const wordsOf = (title) => (typeof title === "string" ? title : title?.textContent);

// One thing of a list. With an address, all of it is a link.
export function line({ href, image, title, text, side }) {
  return h(
    href ? "a" : "div",
    { class: "line", href },
    image,
    h("span", { class: "grow" }, h("span", { class: "name", title: wordsOf(title) }, title), text && h("span", { class: "small soft" }, text)),
    side,
    href && icon("go"),
  );
}

// The link of a row, in its first cell, covers all of it.
export function table(names, rows) {
  return h(
    "div",
    { class: "table" },
    h(
      "table",
      {},
      h("thead", {}, h("tr", {}, names.map((name) => h("th", { scope: "col" }, name)))),
      h("tbody", {}, rows.map((cells) => h("tr", {}, cells.map((cell) => h("td", {}, cell))))),
    ),
  );
}

export function facts(list, kind = "") {
  return h("dl", { class: `facts ${kind}` }, list.filter(Boolean).map(([name, value]) => [h("dt", {}, name), h("dd", {}, value)]));
}

// Each one apart, because what it says can have commas.
export const each = (values) => values.map((value) => h("div", {}, h("bdi", {}, value)));

const share = (done, total) => (total ? (100 * done) / total : 0);

export function bar(done, total, label) {
  const inside = h("div");
  inside.style.width = `${share(done, total)}%`;
  const properties = { class: "bar", role: "progressbar", "aria-label": label };
  return h(
    "div",
    { ...properties, "aria-valuenow": `${done}`, "aria-valuemin": "0", "aria-valuemax": `${total}` },
    inside,
  );
}

export function meter(name, value, done, total) {
  return h("div", { class: "meter" }, h("span", {}, name), bar(done, total, wordsOf(name)), h("span", { class: "small soft" }, value));
}

// `failed` is only for what is not enough. What is not finished yet is not wrong.
export function ring(done, total, text, failed = false) {
  const element = h("div", { class: `ring ${failed ? "bad" : ""}` }, h("strong", {}, text));
  element.style.setProperty("--done", `${share(done, total)}%`);
  return element;
}

export function button(text, onclick, tone = "", extra = {}) {
  return h("button", { type: "button", class: `button ${tone}`, onclick, ...extra }, text);
}

// A button with only a drawing. Its name is read aloud, and seen when pointing at it.
export function tool(image, name, onclick, extra = {}) {
  return h("button", { type: "button", class: "button quiet square", title: name, "aria-label": name, onclick, ...extra }, icon(image));
}

// Something that is on or off, which can be pressed anywhere in its line. It is read in `control`.
export function toggle({ title, text, ...properties }) {
  return h(
    "label",
    { class: "line" },
    h("span", { class: "grow" }, h("span", { class: "name" }, title), text && h("span", { class: "small soft" }, text)),
    h("input", { type: "checkbox", role: "switch", class: "switch", ...properties }),
  );
}

// One of a few ways to see the same thing. `options` gives the value and the name of each one.
export function segments(name, options, current, onchange) {
  const one = ([value, text]) =>
    h("button", { type: "button", "aria-pressed": `${value === current}`, onclick: () => onchange(value) }, text);
  return h("div", { class: "segments", role: "group", "aria-label": name }, options.map(one));
}
