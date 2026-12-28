// Texts of the interface, dates and numbers in the chosen language.

let texts = {};
let plurals;
export let language = "en";

// Uses the chosen language, or the first of the browser that exists.
export async function useLanguage(chosen, available) {
  const wanted = chosen ? [chosen] : navigator.languages;
  const base = (tag) => tag.split("-")[0];
  const found = wanted
    .map((tag) => available.find((known) => known === tag) ?? available.find((known) => base(known) === base(tag)))
    .find(Boolean);
  language = found ?? "en";
  texts = await (await fetch(`/locales/${language}.json`)).json();
  plurals = new Intl.PluralRules(language);
  document.documentElement.lang = language;
}

// Writing systems that begin at the right, and some of their letters.
const FROM_RIGHT = new Set(["Adlm", "Arab", "Hebr", "Nkoo", "Rohg", "Syrc", "Thaa"]);
const LETTERS = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]/;

// In which language the text of an element is, and at which side it begins. One that a certification has
// been given in is not always known.
export function written(tag) {
  try {
    const { script } = new Intl.Locale(tag).maximize();
    return { lang: tag, dir: FROM_RIGHT.has(script) ? "rtl" : "ltr" };
  } catch {
    return { dir: "auto" };
  }
}

// Inside a sentence of the interface, one that begins at the right would move what goes around it.
export const apart = (text) => (LETTERS.test(text) ? `\u2068${text}\u2069` : text);

// With `count`, the text can have a form for each plural: `name.one`, `name.other`.
export function t(name, values = {}) {
  const plural = "count" in values ? texts[`${name}.${plurals.select(values.count)}`] : undefined;
  const text = plural ?? texts[name] ?? texts[`${name}.other`] ?? name;
  return text.replace(/\{(\w+)\}/g, (whole, key) => {
    const value = values[key];
    return typeof value === "number" ? number(value) : value == null ? whole : apart(value);
  });
}

export function has(name) {
  return name in texts;
}

// Some points are quarters.
export function number(value, digits = 2) {
  return new Intl.NumberFormat(language, { maximumFractionDigits: digits, signDisplay: "negative" }).format(value);
}

// A number that is an answer, without rounding it or parting its thousands.
export function exact(value) {
  return new Intl.NumberFormat(language, { maximumFractionDigits: 20, useGrouping: false }).format(value);
}

// Small amounts need more digits: a machine costs cents each hour.
export function money(value) {
  const digits = value > 0 && value < 1 ? 3 : 2;
  const format = { style: "currency", currency: "USD", minimumFractionDigits: 2, maximumFractionDigits: digits };
  return new Intl.NumberFormat(language, format).format(value);
}

// A score as it compares with a mark: one that does not reach it is never rounded up to it.
export function against(value, mark) {
  return number(value, decimals(value, [mark], 2));
}

// Nor is something seen as complete, or as enough, when it is not.
export function percent(done, total, enough = 1) {
  const value = total ? done / total : 0;
  return percentage(value, decimals(value, [1, enough], 2) - 2);
}

// A percentage that somebody has written, from 0 to 1.
export function percentage(value, digits = 10) {
  return new Intl.NumberFormat(language, { style: "percent", maximumFractionDigits: digits }).format(value);
}

function decimals(value, marks, digits) {
  const isTold = (mark) => Number(value.toFixed(digits)) >= mark === value >= mark;
  while (digits < 12 && !marks.every(isTold)) digits += 1;
  return digits;
}

export function date(seconds) {
  const format = { dateStyle: "medium", timeStyle: "short" };
  return new Intl.DateTimeFormat(language, format).format(new Date(seconds * 1000));
}

export function duration(seconds) {
  const [value, unit] = seconds < 60 ? [seconds, "second"] : [Math.round(seconds / 60), "minute"];
  return new Intl.NumberFormat(language, { style: "unit", unit }).format(value);
}

// Minutes in which few think about hours yet.
const SHORT = 4 * 60;

// The time that something lasts. One of days would say nothing in minutes.
export function lasting(count) {
  if (count < SHORT) return t("minutes", { count });
  const parts = [
    [Math.floor(count / 1440), "day"],
    [Math.floor(count / 60) % 24, "hour"],
    [count % 60, "minute"],
  ];
  const one = ([value, unit]) => new Intl.NumberFormat(language, { style: "unit", unit, unitDisplay: "long" }).format(value);
  return new Intl.ListFormat(language).format(parts.filter(([value]) => value > 0).map(one));
}

export function bytes(value) {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"];
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const format = { style: "unit", unit: units[unit], maximumFractionDigits: value < 10 ? 1 : 0 };
  return new Intl.NumberFormat(language, format).format(value);
}

export function languageName(tag) {
  const name = new Intl.DisplayNames([language], { type: "language" }).of(tag);
  return name.charAt(0).toLocaleUpperCase(language) + name.slice(1);
}
