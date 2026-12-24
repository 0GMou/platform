// Creates the elements of the page. Texts are always inserted as text, never as HTML.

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

// The only place that inserts HTML. It always comes from the application, which has already made the
// Markdown of the certification safe.
export function rich(html, tag = "div") {
  const element = h(tag, { class: "text" });
  element.innerHTML = html ?? "";
  return element;
}

export function plain(html) {
  return rich(html).textContent.trim();
}

const SHAPES = {
  pending: "",
  close: "M12 3v9M6 6a8 8 0 1 0 12 0",
  check: "M4 12l5 6L20 6",
  cross: "M5 5l14 14M19 5L5 19",
  up: "M12 20V4M5 11l7-7 7 7",
  down: "M12 4v16M5 13l7 7 7-7",
  notice: "M12 3v11M12 18v3",
  running: "M12 3a9 9 0 1 0 9 9",
};

const SVG = "http://www.w3.org/2000/svg";

export function icon(name) {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", `icon ${name}`);
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(SVG, "path");
  const drawing = {
    d: SHAPES[name],
    fill: "none",
    stroke: "currentColor",
    "stroke-width": "3",
  };
  for (const [key, value] of Object.entries(drawing)) path.setAttribute(key, value);
  svg.append(path);
  return svg;
}

// Drawing of the box of each state. Without a tone, the box is empty. With `null` there is no box.
const LAMPS = { good: "check", bad: "cross", notice: "notice" };

export function tag(text, tone = "", image = LAMPS[tone] ?? "pending") {
  return h("span", { class: `tag ${tone}` }, image && icon(image), text);
}

export function lamp(tone) {
  const image = icon(LAMPS[tone] ?? "pending");
  image.classList.add("lamp");
  return image;
}

// A part of a screen: what it is at one side, and its content at the other.
export function sheet(side, ...content) {
  return h("section", { class: "sheet" }, h("div", { class: "stack tight" }, side), h("div", { class: "stack" }, content));
}

export function facts(list) {
  return h("dl", { class: "facts" }, list.map(([name, value]) => [h("dt", {}, name), h("dd", {}, value)]));
}

export function bar(done, total, label) {
  const inside = h("div");
  inside.style.width = `${total ? (100 * done) / total : 0}%`;
  const properties = { class: "bar", role: "progressbar", "aria-label": label };
  return h(
    "div",
    { ...properties, "aria-valuenow": `${done}`, "aria-valuemin": "0", "aria-valuemax": `${total}` },
    inside,
  );
}

export function button(text, onclick, tone = "", extra = {}) {
  return h("button", { type: "button", class: `button ${tone}`, onclick, ...extra }, text);
}
