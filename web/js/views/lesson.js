// A lesson, with the way to the previous and the next one.

import { get, put } from "../api.js";
import { draw, go } from "../app.js";
import { button, h, rich } from "../dom.js";
import { t } from "../i18n.js";
import { attempt } from "../ui.js";

export async function show({ key, lesson: id }) {
  const lesson = await get(`certifications/${key}/lessons/${id}`);
  const address = (other) => `/certifications/${key}/lessons/${other.id}`;
  const mark = (read) => put(`certifications/${key}/lessons/${id}`, { read });
  const finish = () =>
    attempt(async () => {
      await mark(true);
      await go(lesson.next ? address(lesson.next) : `/certifications/${key}`);
    });
  const forget = () =>
    attempt(async () => {
      await mark(false);
      await draw();
    });
  const facts = [lesson.block, lesson.minutes && t("minutes", { count: lesson.minutes })];
  return {
    title: lesson.title,
    content: h(
      "div",
      { class: "stack wide" },
      h(
        "div",
        { class: "stack tight" },
        h("p", {}, h("a", { href: `/certifications/${key}` }, lesson.certification)),
        h("p", { class: "soft" }, facts.filter(Boolean).join(" · ")),
      ),
      !lesson["has-title"] && h("h1", {}, lesson.title),
      h("article", { lang: lesson.language }, rich(lesson.html)),
      h(
        "div",
        { class: "row" },
        button(t(finishText(lesson)), finish, "main"),
        lesson.read && button(t("lesson.forget"), forget),
      ),
      h(
        "nav",
        { class: "pager" },
        h("div", {}, lesson.previous && [h("div", { class: "small soft" }, t("previous")), h("a", { href: address(lesson.previous) }, lesson.previous.title)]),
        h("div", {}, lesson.next && [h("div", { class: "small soft" }, t("next")), h("a", { href: address(lesson.next) }, lesson.next.title)]),
      ),
    ),
  };
}

function finishText(lesson) {
  if (lesson.read) return lesson.next ? "lesson.go-on" : "lesson.back";
  return lesson.next ? "lesson.finish-and-go-on" : "lesson.finish";
}
