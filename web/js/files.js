// Chooses a disk or a folder of this computer. A page cannot know where a file is, so the application looks for it.

import { post } from "./api.js";
import { button, h, icon, lines } from "./dom.js";
import { bytes, t } from "./i18n.js";
import { dialog } from "./ui.js";

// `use` receives the path. What it says when it fails stays in the dialog.
export const chooseDisk = (title, help, use) => choose({ title, help, use, texts: ["files.path", "files.none", "files.use"] });

// The folder with some files, which are shown to know that it is the right one. `kind` says which ones.
export const chooseFolder = (kind, title, help, use) => choose({ title, help, use, kind, texts: ["files.folder", "files.folder.none", "files.folder.use"] });

function choose({ title, help, use, kind, texts }) {
  const [path, none, accept] = texts;
  const input = h("input", { class: "input", id: "ui:disk-path", type: "text", autocomplete: "off", spellcheck: "false" });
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
  // A folder of another computer can answer after one that was opened later, which is the one to show.
  let last;
  const open = async (folder) => {
    const asked = (last = post("files", { folder, for: kind }));
    await asked.catch(() => {});
    if (asked !== last) return;
    tried(async () => {
      const found = await asked;
      if (kind) input.value = found.folder;
      const pick = (file) => () => {
        input.value = file.path;
        input.focus();
      };
      list.replaceChildren(
        h("p", { class: "small soft address" }, found.folder),
        lines([
          ...(found.parent === null ? [] : [entry("up", t("files.up"), null, () => open(found.parent))]),
          ...found.folders.map((one) => entry("folder", one.name, icon("go"), () => open(one.path))),
          ...found.files.map((one) => entry("systems", one.name, h("span", { class: "small soft" }, bytes(one.size)), kind ? null : pick(one))),
        ]),
        found.files.length ? "" : h("p", { class: "small soft" }, t(none)),
      );
      list.scrollTop = 0;
    });
  };
  const send = (close) =>
    tried(async () => {
      await use(input.value);
      close();
    });
  const onsubmit = (event) => {
    event.preventDefault();
    send(() => input.closest("dialog").close());
  };
  const content = h("form", { class: "stack", onsubmit }, help, h("label", { for: "ui:disk-path" }, t(path)), input, failure, list);
  dialog(title, content, (close) => [button(t("cancel"), close), button(t(accept), () => send(close), "main")]);
  open(null);
}
