// How each kind of question is answered, and how its correction is seen.

import { h, icon, lamp, plain, rich, tag } from "./dom.js";
import { t } from "./i18n.js";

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

export function statement(item) {
  const element = rich(item.text);
  element.classList.add("statement");
  return element;
}

export function feedback(item) {
  const { right, explanation } = item.result;
  const { points, maximum } = item.result;
  const worth = maximum ? t("question.points", { points, maximum }) : t("question.no-points");
  const accepted = item.kind === "text" && resultOf(item) !== "passed";
  return h(
    "div",
    { class: `message stack tight ${toneOf(item)}`, role: "status" },
    h("div", { class: "row spread" }, h("strong", {}, tag(t(`question.${resultOf(item)}`), toneOf(item))), h("span", { class: "small" }, worth)),
    accepted && h("p", {}, t("question.accepted", { answers: right.join(", ") })),
    explanation && rich(explanation),
  );
}

let names = 0;

// Gives the element and how to read the answer, which can already have one in `given`. With a result,
// it shows the correction instead.
export function control(item) {
  return KINDS[item.kind](item, item.result);
}

const KINDS = {
  single: (item, result) => options(item, result, "radio"),
  multiple: (item, result) => options(item, result, "checkbox"),
  order,
  match,
  text,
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
      { class: `choice ${tone || ""}` },
      h("input", properties),
      rich(option.text),
      chosen && h("span", { class: "small" }, t("question.text")),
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

function order(item, result) {
  const texts = new Map(item.options.map((option) => [option.id, option.text]));
  if (result) {
    const rows = result.right.map((id, index) => {
      const place = result.answer?.indexOf(id);
      const isRight = place === index;
      return h(
        "li",
        { class: `choice ${isRight ? "good" : "bad"}` },
        h("span", { class: "place" }, `${index + 1}`),
        rich(texts.get(id)),
        !isRight && result.answer && h("span", { class: "small" }, t("question.your-place", { place: place + 1 })),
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
      "aria-label": t(`question.move-${name}`, { name: plain(texts.get(ids[index])) }),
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
          { class: "choice" },
          h("span", { class: "place" }, `${index + 1}`),
          rich(texts.get(id)),
          arrow(index, -1, 0, "up"),
          arrow(index, 1, 1, "down"),
        ),
      ),
    );
  fill();
  return { element, value: () => [...ids] };
}

function match(item, result) {
  const choices = item.choices.map(plain);
  const rows = item.pairs.map((pair) => {
    if (result) {
      const given = result.answer?.[pair.id];
      const right = result.right[pair.id];
      const isRight = given === right;
      const wrong = !isRight && given !== undefined && h("del", {}, choices[given]);
      return h(
        "div",
        { class: `choice pair ${isRight ? "good" : "bad"}` },
        rich(pair.text),
        h("span", { class: "row grow" }, wrong, h("strong", {}, choices[right])),
        lamp(isRight ? "good" : "bad"),
      );
    }
    const given = item.given?.[pair.id];
    const list = choices.map((choice, index) => h("option", { value: `${index}`, selected: index === given }, choice));
    const properties = { name: pair.id, "aria-label": plain(pair.text) };
    return h(
      "div",
      { class: "choice pair" },
      rich(pair.text),
      h("select", properties, h("option", { value: "" }, t("question.choose")), list),
    );
  });
  const element = h("div", { class: "choices" }, rows);
  const value = () => {
    const chosen = [...element.querySelectorAll("select")].filter((select) => select.value !== "");
    return Object.fromEntries(chosen.map((select) => [select.name, Number(select.value)]));
  };
  return { element, value };
}

function text(item, result) {
  const properties = {
    class: "input",
    type: "text",
    autocomplete: "off",
    spellcheck: "false",
    "aria-label": t("question.text"),
    disabled: Boolean(result),
  };
  const element = h("input", properties);
  element.value = (result ? result.answer : item.given) ?? "";
  return { element, value: () => element.value };
}
