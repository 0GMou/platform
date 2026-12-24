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
  library: "M4 4h6v16H4zM10 4h6v16h-6M17 5l3-1 3 15-3 1z",
  catalog: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  labs: "M3 4h18v12H3zM8 20h8M12 16v4M7 8l3 2-3 2",
  progress: "M4 20V10M10 20V4M16 20v-7M22 20H2",
  activity: "M2 12h5l3-8 4 16 3-8h5",
  settings: "M4 6h10M18 6h2M4 12h2M10 12h10M4 18h10M18 18h2M16 4v4M8 10v4M16 16v4",
  close: "M12 3v9M6 6a8 8 0 1 0 12 0",
  check: "M4 12l5 6L20 6",
  cross: "M5 5l14 14M19 5L5 19",
  up: "M12 20V4M5 11l7-7 7 7",
  down: "M12 4v16M5 13l7 7 7-7",
  notice: "M12 4v10M12 18v1",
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
    "stroke-width": "2",
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
  };
  for (const [key, value] of Object.entries(drawing)) path.setAttribute(key, value);
  svg.append(path);
  return svg;
}

export function tag(text, tone = "", image) {
  return h("span", { class: `tag ${tone}` }, image && icon(image), text);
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
