// Images of the systems from which the labs are made.

import { get, remove } from "../api.js";
import { button, card, facts, tag } from "../dom.js";
import { bytes, t } from "../i18n.js";
import { usage } from "../labs.js";
import { confirm, empty } from "../ui.js";
import { latelyInLabs } from "./activity.js";

export async function show() {
  const [all, tasks] = await Promise.all([get("labs"), get("activity")]);
  const { images } = all;
  return {
    title: t("menu.systems"),
    text: t("systems.help"),
    live: ["labs"],
    content: images.length ? [images.map(one), usage(all, "grows"), latelyInLabs(tasks)] : empty("systems", t("systems.empty")),
  };
}

function one(image) {
  const ask = () =>
    confirm(t("systems.delete"), t("systems.delete.question", { name: image.title }), t("systems.delete"), () => remove(`images/${image.id}`), "danger");
  return card(
    { title: image.title, image: "systems", side: tag(t(image.used ? "systems.used" : "systems.unused"), image.used ? "good" : "") },
    facts([[t("systems.size"), bytes(image.size)]]),
    !image.used && button(t("systems.delete"), ask),
  );
}
