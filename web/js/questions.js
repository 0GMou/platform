// How each kind of question is answered, and how its correction is seen.

import { EMPTY, h, icon, isPicture, lamp, plain, rich, tag, whenGone } from "./dom.js";
import { against, apart, exact, language, percent, t, written } from "./i18n.js";

export function resultOf(item) {
  const { fraction } = item.result;
  if (fraction === null) return "blank";
  if (fraction >= 1) return "passed";
  return fraction > 0 ? "partial" : "failed";
}

export function toneOf(item) {
  if (!item.result) return "";
  return { passed: "good", partial: "notice", failed: "bad", blank: "" }[resultOf(item)];
}

// A text with gaps is where they are answered, so it is not said before.
export function statement(item) {
  const warning = item.penalty && !item.result && h("p", { class: "small soft" }, penalty(item));
  if (item.gaps) return warning;
  const element = rich(item.text, item.language);
  element.classList.add("statement");
  return [element, warning];
}

export const penalty = (item) => t("question.penalty", { part: percent(item.penalty, 1) });

export function feedback(item) {
  const { right, explanation } = item.result;
  const { points, maximum } = item.result;
  const worth = maximum ? t("question.points", { points: against(points, maximum), maximum }) : t("question.no-points");
  const answers = { text: () => right.map(apart).join(" · "), number: () => [exact(right), item.unit].filter(Boolean).join(" ") }[item.kind];
  const accepted = answers && resultOf(item) !== "passed";
  return h(
    "div",
    { class: `message stack tight ${toneOf(item)}`, role: "status" },
    h("div", { class: "row spread" }, h("strong", {}, tag(t(`question.${resultOf(item)}`), toneOf(item))), h("span", { class: "small" }, worth)),
    accepted && h("p", {}, t("question.accepted", { answers: answers() })),
    explanation && rich(explanation, item.language),
  );
}

// Without the marks of the thousands, which are not the same in every language.
const NUMBER = /^\s*[-+]?(\d+([.,]\d*)?|[.,]\d+)(e[-+]?\d+)?\s*$/i;

export function isBlank(answer) {
  if (answer === null || typeof answer === "number") return answer === null;
  return typeof answer === "string" ? !answer.trim() : Object.values(answer).every(isBlank);
}

// What an answer still needs to be corrected, because it cannot be changed afterwards.
export function lacking({ kind }, answer) {
  if (isBlank(answer)) return "answer";
  return kind === "number" && !NUMBER.test(answer) ? "number" : null;
}

let names = 0;

// Gives the element and how to read the answer, which can already have one in `given`. With a result,
// it shows the correction instead.
export function control(item) {
  return KINDS[item.kind](item, item.result);
}

// The last answer written, and to which question of which attempt. The screen can be drawn again before it is
// sent or saved.
let last = {};

// The control of a question that is being answered, which goes on with what was written in it.
export function answering(item, place) {
  if (last.place === place && !item.result) item.given = last.value();
  const answer = control(item);
  answer.element.addEventListener("input", () => (last = { place, value: answer.value }));
  return answer;
}

const KINDS = {
  single: (item, result) => options(item, result, "radio"),
  multiple: (item, result) => options(item, result, "checkbox"),
  order,
  match,
  text,
  number,
  gaps,
  hotspot,
};

function options(item, result, type) {
  const name = `question-${names++}`;
  const given = [(result ? result.answer : item.given) ?? []].flat();
  const right = result ? [result.right].flat() : [];
  const rows = item.options.map((option) => {
    const chosen = given.includes(option.id);
    const properties = { type, name, value: option.id, checked: chosen, disabled: Boolean(result) };
    const isRight = right.includes(option.id);
    // Marks the right options, and the chosen ones that are wrong.
    const tone = result && (isRight ? "good" : chosen ? "bad" : "");
    return h(
      "label",
      { class: `choice ${tone || ""}`, ...written(item.language) },
      h("input", properties),
      result?.explanations[option.id] ? h("div", { class: "grow stack tight" }, rich(option.text, item.language), explained(result.explanations[option.id], item)) : rich(option.text, item.language),
      chosen && h("span", { class: "small", ...written(language) }, t("question.text")),
      tone && lamp(tone),
    );
  });
  const element = h(
    "fieldset",
    { class: "choices", "aria-label": t(`question.${item.kind}`) },
    type === "checkbox" && !result && h("p", { class: "soft" }, t("question.multiple")),
    rows,
  );
  const marked = () => [...element.querySelectorAll("input:checked")].map((input) => input.value);
  return { element, value: () => (type === "radio" ? (marked()[0] ?? null) : marked()) };
}

function explained(html, item) {
  const element = rich(html, item.language);
  element.classList.add("small", "soft");
  return element;
}

// An image without a description still has a place.
const nameOf = (html, index) => plain(html) || t("question.option", { position: index + 1 });

function order(item, result) {
  const texts = new Map(item.options.map((option) => [option.id, option.text]));
  if (result) {
    const rows = result.right.map((id, index) => {
      const place = result.answer?.indexOf(id);
      const isRight = place === index;
      return h(
        "li",
        { class: `choice ${isRight ? "good" : "bad"}`, ...written(item.language) },
        h("span", { class: "place" }, `${index + 1}`),
        rich(texts.get(id), item.language),
        !isRight && result.answer && h("span", { class: "small", ...written(language) }, t("question.your-place", { place: place + 1 })),
        lamp(isRight ? "good" : "bad"),
      );
    });
    return { element: h("ol", { class: "choices" }, rows) };
  }
  const ids = item.given ? [...item.given] : item.options.map((option) => option.id);
  const element = h("ol", { class: "choices" });
  const swap = (from, to, direction) => {
    [ids[from], ids[to]] = [ids[to], ids[from]];
    fill();
    // The focus follows the option, to be able to press again.
    const buttons = element.children[to].querySelectorAll("button");
    (buttons[direction].disabled ? buttons[1 - direction] : buttons[direction]).focus();
    element.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const arrow = (index, step, direction, name) => {
    const properties = {
      type: "button",
      class: "button square",
      "aria-label": t(`question.move-${name}`, { name: nameOf(texts.get(ids[index]), index) }),
      disabled: !(index + step in ids),
      onclick: () => swap(index, index + step, direction),
    };
    return h("button", properties, icon(name));
  };
  const fill = () =>
    element.replaceChildren(
      ...ids.map((id, index) =>
        h(
          "li",
          { class: "choice", ...written(item.language) },
          h("span", { class: "place" }, `${index + 1}`),
          rich(texts.get(id), item.language),
          arrow(index, -1, 0, "up"),
          arrow(index, 1, 1, "down"),
        ),
      ),
    );
  fill();
  return { element, value: () => [...ids] };
}

function match(item, result) {
  // A list only has room for text, so its images are seen before, each one with its number.
  const hasPictures = item.choices.some(isPicture);
  const choices = item.choices.map((choice, index) => (hasPictures ? `${index + 1}. ` : "") + nameOf(choice, index));
  const seen = item.choices.map((choice, index) => h("li", { class: "choice" }, h("span", { class: "place" }, `${index + 1}`), rich(choice, item.language)));
  const rows = item.pairs.map((pair, index) => {
    if (result) {
      const given = result.answer?.[pair.id];
      const right = result.right[pair.id];
      const isRight = given === right;
      const wrong = !isRight && given !== undefined && h("del", {}, choices[given]);
      return h(
        "div",
        { class: `choice pair ${isRight ? "good" : "bad"}`, ...written(item.language) },
        rich(pair.text, item.language),
        h("span", { class: "row grow" }, wrong, h("strong", {}, choices[right])),
        lamp(isRight ? "good" : "bad"),
      );
    }
    const given = item.given?.[pair.id];
    const list = choices.map((choice, index) => h("option", { value: `${index}`, selected: index === given }, choice));
    const properties = { name: pair.id, "aria-label": nameOf(pair.text, index) };
    return h(
      "div",
      { class: "choice pair", ...written(item.language) },
      rich(pair.text, item.language),
      h("select", properties, h("option", { value: "" }, t("question.choose")), list),
    );
  });
  const element = h("div", { class: "choices" }, hasPictures && h("ol", { class: "choices seen" }, seen), rows);
  const value = () => {
    const chosen = [...element.querySelectorAll("select")].filter((select) => select.value !== "");
    return Object.fromEntries(chosen.map((select) => [select.name, Number(select.value)]));
  };
  return { element, value };
}

function text(item, result) {
  const element = field({ class: "input" }, t("question.text"), result);
  element.value = (result ? result.answer : item.given) ?? "";
  return { element, value: () => element.value };
}

function field(properties, name, result) {
  return h("input", { type: "text", dir: "auto", autocomplete: "off", spellcheck: "false", "aria-label": name, disabled: Boolean(result), ...properties });
}

function number(item, result) {
  const input = field({ class: "input", inputmode: "decimal" }, t("question.number"), result);
  input.value = (result ? result.answer : item.given) ?? "";
  const element = h("label", { class: "row number", ...written(item.language) }, input, item.unit && h("span", {}, item.unit));
  return { element, value: () => input.value };
}

// The gaps go inside the text, wherever they are: in a sentence, in a command or in a file. The application
// marks them, because the value of a variable can be written as one of them.
function gaps(item, result) {
  const element = rich(item.text, item.language);
  element.classList.add("statement", "gaps");
  const known = new Map(item.gaps.map((gap) => [gap.id, gap]));
  const marks = [...element.querySelectorAll("[data-gap]")].filter((mark) => known.has(mark.dataset.gap));
  marks.forEach((mark, index) => mark.replaceWith(gap(known.get(mark.dataset.gap), index + 1, item, result)));
  // One can be inside a link, which is not opened by answering.
  element.addEventListener("click", (event) => event.target.closest("[name]") && event.preventDefault());
  const fields = () => [...element.querySelectorAll("[name]")].filter((one) => one.value !== "");
  return { element, value: () => Object.fromEntries(fields().map((one) => [one.name, one.value])) };
}

function gap({ id, choices }, position, item, result) {
  const name = t("question.gap", { position });
  if (result) {
    const given = result.answer?.[id];
    const isRight = result.gaps[id];
    return h("span", { class: `gap ${isRight ? "good" : "bad"}` }, isRight ? given : [given && h("del", {}, given), h("strong", {}, result.right[id][0])], lamp(isRight ? "good" : "bad"));
  }
  const given = item.given?.[id] ?? "";
  if (choices) {
    const list = choices.map((choice) => h("option", { value: choice, selected: choice === given }, choice));
    return h("select", { class: "gap", name: id, "aria-label": name }, h("option", { value: "" }, EMPTY), list);
  }
  const input = field({ class: "gap", name: id, placeholder: EMPTY }, name);
  input.value = given;
  return input;
}

// Over the image there is only room for how each area was.
function chosenOf({ areas }, given) {
  const names = areas.filter(({ id }) => given.includes(id)).map(({ title }) => title);
  return names.length > 0 && h("p", { class: "small" }, `${t("question.text")}: ${apart(names.join(", "))}`);
}

// Its areas are always marked, so that they can also be chosen without seeing the image.
function hotspot(item, result) {
  const name = `question-${names++}`;
  const given = (result ? result.answer : item.given) ?? [];
  const size = ({ width, height }) => width * height;
  const areas = item.areas.map((area) => {
    const chosen = given.includes(area.id);
    const isRight = result?.right.includes(area.id);
    const tone = result && (isRight ? "good" : chosen ? "bad" : "");
    const title = result && chosen ? `${area.title}. ${t("question.text")}` : area.title;
    const input = h("input", { type: item.several ? "checkbox" : "radio", name, value: area.id, checked: chosen, disabled: Boolean(result), "aria-label": title });
    const element = h("label", { class: `area ${tone || ""}`, title }, input, tone && lamp(tone));
    const { x, y, width, height } = area;
    Object.assign(element.style, { left: `${x}%`, top: `${y}%`, width: `${width}%`, height: `${height}%` });
    // The smaller of two that overlap goes on top, or it could not be pressed.
    element.style.zIndex = `${item.areas.filter((other) => size(other) > size(area)).length}`;
    return element;
  });
  const image = h("img", { src: item.image, alt: "" });
  const board = h("div", { class: "hotspot" }, image, areas);
  // The areas have no place without it, but what was marked in them is still the answer.
  whenGone(image, (notice) => {
    board.before(notice);
    board.hidden = true;
  });
  const element = h(
    "fieldset",
    { class: "choices", "aria-label": t("question.hotspot") },
    item.several && !result && h("p", { class: "soft" }, t("question.multiple")),
    board,
    result && chosenOf(item, given),
  );
  return { element, value: () => [...element.querySelectorAll("input:checked")].map((input) => input.value) };
}
