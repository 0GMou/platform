// Results of every certification, also of those that are no longer installed.

import { get } from "../api.js";
import { bar, h, tag } from "../dom.js";
import { date, number, percent, t } from "../i18n.js";
import { empty, origin } from "../ui.js";

export async function show() {
  const items = await get("progress");
  return {
    title: t("menu.progress"),
    live: ["library"],
    content: h(
      "div",
      { class: "stack wide" },
      h("h1", {}, t("menu.progress")),
      items.length ? items.map((item) => section(item, items)) : empty(t("progress.empty")),
    ),
  };
}

function section(item, items) {
  const title = item.removed ? item.title : h("a", { href: `/certifications/${item.key}` }, item.title);
  return h(
    "section",
    { class: "stack" },
    h(
      "div",
      { class: "row spread" },
      h("h2", {}, title),
      item.removed && tag(t("progress.removed")),
      item.total > 0 && h("span", { class: "soft" }, t("progress.percent", { percent: percent(item.done, item.total) })),
    ),
    origin(item, items),
    item.total > 0 && h("div", { class: "cards tight" }, item.blocks.filter((block) => block.total).map(progressOf)),
    item.attempts.length > 0 ? attempts(item.attempts) : h("p", { class: "soft" }, t("progress.no-attempts")),
  );
}

function progressOf(block) {
  return h(
    "div",
    { class: "stack tight" },
    h("div", { class: "row spread" }, block.title, h("span", { class: "soft" }, t("progress.of", block))),
    bar(block.done, block.total, block.title),
  );
}

function attempts(list) {
  const rows = list.map((attempt) =>
    h(
      "li",
      {},
      h(
        "a",
        { href: `/attempts/${attempt.id}` },
        h("span", { class: "name" }, attempt.title),
        h("span", { class: "soft small" }, date(attempt.started)),
        attempt.finished
          ? tag(
              t("progress.score", { points: number(attempt.points), maximum: number(attempt.maximum) }),
              attempt.points >= attempt.maximum ? "good" : "",
            )
          : tag(t("progress.open"), "notice"),
      ),
    ),
  );
  return h("ul", { class: "items" }, rows);
}
