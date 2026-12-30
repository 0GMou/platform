// Requests to the application.

import { has, language, t } from "./i18n.js";

// What to say of an error. Closing programs of this computer does nothing if it is another one that
// lacks something.
export function reasonOf(code, facts) {
  const inside = `error.${code}.machines`;
  if (facts?.machines && has(inside)) return t(inside, { machines: facts.machines.join(", ") });
  const made = `error.${code}.engine`;
  if (facts?.engine && has(made)) return t(made, facts);
  const elsewhere = `error.${code}.elsewhere`;
  return facts?.environment && has(elsewhere) ? t(elsewhere, { name: t(`environment.${facts.environment}`) }) : t(`error.${code}`);
}

export class Failure extends Error {
  constructor(code, detail, facts) {
    super(has(`error.${code}`) ? reasonOf(code, facts) : t("error.unknown"));
    this.code = code;
    this.detail = detail;
    this.facts = facts;
  }
}

async function request(method, path, body, more) {
  // To see if it can keep the answer, the browser makes those who ask for the same thing wait for each other,
  // also in other tabs. The answers of the application are never kept.
  const options = { method, cache: "no-store", ...more };
  if (body !== undefined) options.body = typeof body === "string" ? body : JSON.stringify(body);
  let response;
  try {
    response = await fetch(`/api/${path}?language=${language}`, options);
  } catch {
    throw new Failure("closed");
  }
  const content = await response.json();
  if (!response.ok) throw new Failure(content.error, content.detail, content.facts);
  return content;
}

export const get = (path) => request("GET", path);
export const post = (path, body) => request("POST", path, body);
export const put = (path, body) => request("PUT", path, body);
export const patch = (path, body) => request("PATCH", path, body);
export const remove = (path, body) => request("DELETE", path, body);
// Asks something of an attempt. The code says which one is seen here, because the number can be already of
// another one.
export const ask = ({ id, code }, action, body) => post(`attempts/${id}/${action}`, { ...body, code });
// The same from a page that goes away, which does not take it with it.
export const leave = ({ id, code }, action, body) => request("POST", `attempts/${id}/${action}`, { ...body, code }, { keepalive: true });
