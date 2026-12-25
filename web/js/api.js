// Requests to the application.

import { has, language, t } from "./i18n.js";

export class Failure extends Error {
  constructor(code, detail, facts) {
    super(has(`error.${code}`) ? t(`error.${code}`) : t("error.unknown"));
    this.code = code;
    this.detail = detail;
    this.facts = facts;
  }
}

async function request(method, path, body) {
  const options = { method };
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
export const remove = (path) => request("DELETE", path);
