// Clocks that go down, wherever they are on the page.

import { h } from "./dom.js";

// Seconds before the end in which it changes its color.
const HURRY = 5 * 60;
const TICK = 250;

export function time(seconds) {
  const two = (value) => `${value}`.padStart(2, "0");
  return `${Math.floor(seconds / 3600)}:${two(Math.floor(seconds / 60) % 60)}:${two(seconds % 60)}`;
}

// Goes down until a moment. Reading it aloud every second would not let the learner work.
export function clock(until) {
  return update(h("span", { class: "clock", role: "timer", "aria-live": "off", "data-until": `${until}` }));
}

function update(element) {
  const left = Math.max(0, Math.ceil(Number(element.dataset.until) - Date.now() / 1000));
  element.textContent = time(left);
  element.classList.toggle("late", left <= HURRY);
  return element;
}

setInterval(() => document.querySelectorAll("[data-until]").forEach(update), TICK);
