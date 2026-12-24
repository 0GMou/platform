// Images of the systems from which the labs are made.

import { get, remove } from "../api.js";
import { button, card, h, table, tag } from "../dom.js";
import { bytes, t } from "../i18n.js";
import { confirm, empty } from "../ui.js";

export async function show() {
  const { images } = await get("labs");
  const names = [t("systems.name"), t("systems.size"), t("labs.state"), ""];
  return {
    title: t("menu.systems"),
    text: t("systems.help"),
    live: ["labs"],
    content: images.length ? card({ flush: true }, table(names, images.map(row))) : empty("systems", t("systems.empty")),
  };
}

function row(image) {
  const ask = () =>
    confirm(t("systems.delete"), t("systems.delete.question", { name: image.title }), t("systems.delete"), () => remove(`images/${image.id}`), "danger");
  return [
    h("span", { class: "name" }, image.title),
    bytes(image.size),
    tag(t(image.used ? "systems.used" : "systems.unused"), image.used ? "good" : ""),
    !image.used && button(t("systems.delete"), ask, "small"),
  ];
}
