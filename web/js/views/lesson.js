// A lesson: its text, and at the side the others of its block.

import { get, put } from "../api.js";
import { draw, go } from "../app.js";
import { stopped } from "../author.js";
import { button, card, h, rich, said, tag } from "../dom.js";
import { t, written } from "../i18n.js";
import { overview } from "../modules/blocks.js";
import * as theory from "../modules/theory.js";
import { attempt } from "../ui.js";

export async function show({ key, lesson: id }) {
  const [lesson, certification] = await Promise.all([get(`certifications/${key}/lessons/${id}`), get(`certifications/${key}`)]);
  const section = `/certifications/${key}/theory`;
  const block = certification.blocks.find(({ lessons }) => lessons.some((other) => other.id === id));
  const address = (other) => `/certifications/${key}/lessons/${other.id}`;
  const mark = (read) => put(`certifications/${key}/lessons/${id}`, { read });
  const finish = () =>
    attempt(async () => {
      await mark(true);
      await go(lesson.next ? address(lesson.next) : section);
    });
  const forget = () =>
    attempt(async () => {
      await mark(false);
      await draw();
    });
  const other = (name, neighbour) =>
    h("div", {}, neighbour && [h("span", { class: "small soft" }, t(name)), h("a", { href: address(neighbour) }, said(neighbour.title, lesson.language))]);
  return {
    certification: key,
    section,
    trail: [[said(lesson.certification, lesson.language), `/certifications/${key}`], [t("module.theory"), section]],
    title: lesson.title,
    titled: true,
    notice: stopped(certification),
    live: certification.draft && ["library"],
    marks: [lesson.minutes && tag(t("minutes", { count: lesson.minutes })), lesson.read && tag(t("lesson.read"), "good")],
    content: h(
      "div",
      { class: "card reading long" },
      h("article", written(lesson.language), !lesson["has-title"] && h("h1", {}, lesson.title), rich(lesson.html, lesson.language)),
      h("nav", { class: "pager", "aria-label": t("module.theory") }, [
        other("previous", lesson.previous),
        h("div", {}, button(t(finishText(lesson)), finish, "main"), lesson.read && button(t("lesson.forget"), forget, "quiet")),
        other("next", lesson.next),
      ]),
    ),
    side: [card({ title: said(block.title, lesson.language), image: "theory", flush: true }, theory.lessonsOf(certification, block, id)), overview(certification, theory, [])],
  };
}

function finishText(lesson) {
  if (lesson.read) return lesson.next ? "lesson.go-on" : "lesson.back";
  return lesson.next ? "lesson.finish-and-go-on" : "lesson.finish";
}
