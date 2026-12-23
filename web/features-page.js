import init, { DemitasseSession } from "./pkg/demitasse_wasm.js";
import { compareOutcomes, toOutcome } from "./compare.js";
import { EXPECTED } from "./data/expected.js";
import { FEATURE_GROUPS } from "./data/features.js";
import { showVersion } from "./version.js";

const MAX_STEPS = 1_000_000;
const STATUS_LABELS = { ok: "JDK と同じ", diff: "JDK と違う", ng: "非対応" };

const filtersEl = document.getElementById("filters");
const contentsEl = document.getElementById("contents");
const listEl = document.getElementById("feature-list");
const loadError = document.getElementById("load-error");

function element(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

function runDemitasse(feature) {
  const session = new DemitasseSession(feature.code, MAX_STEPS, null);
  try {
    return toOutcome(JSON.parse(session.run_with_stdin(feature.stdin ?? "")));
  } finally {
    session.free();
  }
}

function renderOutcome(title, outcome) {
  const box = element("div", "outcome");
  box.append(element("h4", "", title));
  const pre = element("pre", "", outcome.output);
  if (outcome.error) {
    const kind = { compile_error: "コンパイルエラー", runtime_error: "実行時エラー" }[outcome.status];
    if (kind) box.firstChild.append(element("span", "outcome-kind", kind));
    pre.append(element("span", "outcome-error", outcome.error));
  }
  box.append(pre);
  return box;
}

function renderFeature(feature) {
  const actual = runDemitasse(feature);
  const status = compareOutcomes(EXPECTED[feature.id], actual);
  const article = element("article", "feature");
  article.id = feature.id;
  article.dataset.status = status;

  const heading = element("h3", "", feature.title);
  heading.append(element("span", `status status-${status}`, STATUS_LABELS[status]));
  const link = element("a", "try-link", "動かしてみる");
  link.href = `./index.html#feature-${feature.id}`;
  link.setAttribute("aria-label", `${feature.title}をプレイグラウンドで動かしてみる`);
  const header = element("header");
  header.append(heading, link);
  article.append(header);
  if (feature.note) article.append(element("p", "note", feature.note));

  const body = element("div", "feature-body");
  const outcomes = element("div", "outcomes");
  outcomes.append(renderOutcome("JDK 25", EXPECTED[feature.id]), renderOutcome("Demitasse", actual));
  body.append(element("pre", "code", feature.code.trimEnd()), outcomes);
  article.append(body);
  return article;
}

function applyFilter(status) {
  for (const button of filtersEl.children) {
    button.setAttribute("aria-pressed", String(button.dataset.status === status));
  }
  for (const section of listEl.children) {
    let isEmpty = true;
    for (const article of section.querySelectorAll("article")) {
      article.hidden = status !== "all" && article.dataset.status !== status;
      isEmpty &&= article.hidden;
    }
    section.hidden = isEmpty;
    contentsEl.querySelector(`[href="#${section.id}"]`).hidden = isEmpty;
  }
}

function renderFilters() {
  const articles = [...listEl.querySelectorAll("article")];
  for (const [status, label] of Object.entries({ all: "すべて", ...STATUS_LABELS })) {
    const count = articles.filter((a) => status === "all" || a.dataset.status === status).length;
    const button = element("button", "filter", `${label} ${count}`);
    button.dataset.status = status;
    button.addEventListener("click", () => applyFilter(status));
    filtersEl.append(button);
  }
  applyFilter("all");
}

showVersion();
try {
  await init();
  for (const [index, group] of FEATURE_GROUPS.entries()) {
    const section = element("section");
    section.id = `group-${index + 1}`;
    const link = element("a", "", group.title);
    link.href = `#${section.id}`;
    contentsEl.append(link);
    section.append(element("h2", "", group.title));
    if (group.note) section.append(element("p", "note", group.note));
    section.append(...group.features.map(renderFeature));
    listEl.append(section);
  }
  renderFilters();
  if (location.hash) document.getElementById(location.hash.slice(1))?.scrollIntoView();
} catch (error) {
  loadError.textContent = `Demitasse を読み込めませんでした。${error}`;
  loadError.hidden = false;
}
