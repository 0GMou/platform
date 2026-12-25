// Chooses a disk of this computer. A page cannot know where a file is, so the application looks for it.

import { post } from "./api.js";
import { button, h, icon, lines } from "./dom.js";
import { bytes, t } from "./i18n.js";
import { dialog } from "./ui.js";

// `use` receives the path. What it says when it fails stays in the dialog.
export function chooseDisk(title, help, use) {
  const input = h("input", { class: "input", id: "disk-path", type: "text", autocomplete: "off", spellcheck: "false" });
  const failure = h("p", { class: "message bad", role: "alert", hidden: true });
  const list = h("div", { class: "files" });

  const tried = async (work) => {
    failure.hidden = true;
    try {
      await work();
    } catch (error) {
      failure.textContent = error.message;
      failure.hidden = false;
    }
  };
  const entry = (image, name, side, onclick) => h("button", { type: "button", class: "line", onclick }, icon(image), h("span", { class: "grow name" }, name), side);
  const open = (folder) =>
    tried(async () => {
      const found = await post("files", { folder });
      const pick = (file) => () => {
        input.value = file.path;
        input.focus();
      };
      list.replaceChildren(
        h("p", { class: "small soft address" }, found.folder),
        lines([
          ...(found.parent === null ? [] : [entry("up", t("files.up"), null, () => open(found.parent))]),
          ...found.folders.map((one) => entry("folder", one.name, icon("go"), () => open(one.path))),
          ...found.files.map((one) => entry("systems", one.name, h("span", { class: "small soft" }, bytes(one.size)), pick(one))),
        ]),
        found.files.length ? "" : h("p", { class: "small soft" }, t("files.none")),
      );
      list.scrollTop = 0;
    });
  const send = (close) =>
    tried(async () => {
      await use(input.value);
      close();
    });
  const onsubmit = (event) => {
    event.preventDefault();
    send(() => input.closest("dialog").close());
  };
  const content = h("form", { class: "stack", onsubmit }, help, h("label", { for: "disk-path" }, t("files.path")), input, failure, list);
  dialog(title, content, (close) => [button(t("cancel"), close), button(t("files.use"), () => send(close), "main")]);
  open(null);
}
