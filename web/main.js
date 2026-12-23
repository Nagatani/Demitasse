import init, { DemitasseSession } from "./pkg/demitasse_wasm.js";
import { formatDiagnostic } from "./compare.js";
import { FEATURE_GROUPS } from "./data/features.js";
import { SAMPLE_GROUPS } from "./data/samples.js";
import { showVersion } from "./version.js";

const sampleList = document.getElementById("sample-list");
const sidebar = document.getElementById("sidebar");
const sidebarToggle = document.getElementById("sidebar-toggle");
const maxStepsInput = document.getElementById("max-steps");
const runBtn = document.getElementById("run-btn");
const clearBtn = document.getElementById("clear-btn");
const wasmStatus = document.getElementById("wasm-status");
const execMeta = document.getElementById("exec-meta");
const editor = document.getElementById("code-editor");
const lineNumbers = document.getElementById("line-numbers");
const consoleOutput = document.getElementById("console-output");
const stdinForm = document.getElementById("stdin-form");
const stdinPrompt = document.getElementById("stdin-prompt");
const stdinInput = document.getElementById("stdin-input");
const stdinEofBtn = document.getElementById("stdin-eof");
let stdinEcho = "";
const fileTabsEl = document.getElementById("file-tabs");
const addFileBtn = document.getElementById("add-file-btn");

let files = [];
let activeFileIndex = 0;
let activeSession = null;
let startTime = 0;

function renderFileTabs() {
  fileTabsEl.innerHTML = "";
  files.forEach((f, idx) => {
    const tab = document.createElement("div");
    tab.className = "file-tab" + (idx === activeFileIndex ? " active" : "");
    const label = document.createElement("span");
    label.textContent = f.name;
    tab.appendChild(label);
    tab.addEventListener("click", () => {
      files[activeFileIndex].code = editor.value;
      activeFileIndex = idx;
      editor.value = files[activeFileIndex].code;
      updateLineNumbers();
      renderFileTabs();
    });
    if (files.length > 1) {
      const closeBtn = document.createElement("button");
      closeBtn.className = "file-tab-close";
      closeBtn.textContent = "×";
      closeBtn.title = "ファイルを閉じる";
      closeBtn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        files[activeFileIndex].code = editor.value;
        files.splice(idx, 1);
        if (activeFileIndex >= files.length) {
          activeFileIndex = files.length - 1;
        }
        editor.value = files[activeFileIndex].code;
        updateLineNumbers();
        renderFileTabs();
      });
      tab.appendChild(closeBtn);
    }
    fileTabsEl.appendChild(tab);
  });
}

addFileBtn.addEventListener("click", () => {
  const name = prompt("新しいファイル名（例: Helper.java）:", `Class${files.length + 1}.java`);
  if (!name || !name.trim()) return;
  const trimmed = name.trim();
  const className = trimmed.replace(/\.java$/, "");
  files[activeFileIndex].code = editor.value;
  files.push({
    name: trimmed.endsWith(".java") ? trimmed : trimmed + ".java",
    code: `public class ${className} {\n    \n}\n`,
  });
  activeFileIndex = files.length - 1;
  editor.value = files[activeFileIndex].code;
  updateLineNumbers();
  renderFileTabs();
});

function updateLineNumbers() {
  const count = editor.value.split("\n").length;
  let text = "";
  for (let i = 1; i <= count; i++) {
    text += i + (i < count ? "\n" : "");
  }
  lineNumbers.textContent = text;
}

editor.addEventListener("input", updateLineNumbers);
editor.addEventListener("scroll", () => {
  lineNumbers.scrollTop = editor.scrollTop;
});
editor.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
    e.preventDefault();
    if (!runBtn.disabled) {
      runProgram();
    }
  } else if (e.key === "Tab") {
    e.preventDefault();
    const start = editor.selectionStart;
    const end = editor.selectionEnd;
    editor.value =
      editor.value.substring(0, start) + "    " + editor.value.substring(end);
    editor.selectionStart = editor.selectionEnd = start + 4;
    updateLineNumbers();
  }
});

function openFiles(newFiles) {
  stopSession();
  clearConsole();
  files = newFiles.map((f) => ({ name: f.name, code: f.code }));
  activeFileIndex = 0;
  editor.value = files[0].code;
  editor.scrollTop = 0;
  updateLineNumbers();
  renderFileTabs();
}

function renderSampleList() {
  for (const group of SAMPLE_GROUPS) {
    const heading = document.createElement("h2");
    heading.textContent = group.title;
    const list = document.createElement("ul");
    for (const sample of group.samples) {
      const link = document.createElement("a");
      link.href = `#${sample.id}`;
      link.textContent = sample.title;
      const item = document.createElement("li");
      item.appendChild(link);
      list.appendChild(item);
    }
    sampleList.append(heading, list);
  }
}

/** URL の `#…` が示すサンプル（`#feature-…` は「対応状況」の項目）を開く */
function openFromHash() {
  const id = decodeURIComponent(location.hash.slice(1));
  const feature = FEATURE_GROUPS.flatMap((g) => g.features).find((f) => `feature-${f.id}` === id);
  const samples = SAMPLE_GROUPS.flatMap((g) => g.samples);
  const sample = samples.find((s) => s.id === id) ?? samples[0];
  openFiles(feature ? [{ name: "Main.java", code: feature.code }] : sample.files);
  for (const link of sampleList.querySelectorAll("a")) {
    const isCurrent = !feature && link.hash === `#${sample.id}`;
    if (isCurrent) link.setAttribute("aria-current", "true");
    else link.removeAttribute("aria-current");
  }
  closeSidebar();
}

function closeSidebar() {
  sidebar.classList.remove("open");
  sidebarToggle.setAttribute("aria-expanded", "false");
}

sidebarToggle.addEventListener("click", () => {
  const isOpen = sidebar.classList.toggle("open");
  sidebarToggle.setAttribute("aria-expanded", String(isOpen));
});
sampleList.addEventListener("click", (e) => {
  // 開いているサンプルをもう一度選んだら、元のコードに戻す
  if (e.target instanceof HTMLAnchorElement && e.target.hash === location.hash) openFromHash();
});
window.addEventListener("hashchange", openFromHash);

function clearConsole() {
  consoleOutput.textContent = "";
  execMeta.textContent = "";
  stdinForm.classList.add("hidden");
}

function appendText(text, className = "") {
  if (!text) return;
  if (className) {
    const span = document.createElement("span");
    span.className = className;
    span.textContent = text;
    consoleOutput.appendChild(span);
  } else {
    consoleOutput.appendChild(document.createTextNode(text));
  }
  consoleOutput.scrollTop = consoleOutput.scrollHeight;
}

function appendError(diag) {
  const div = document.createElement("div");
  div.className = "console-line-error";
  div.textContent = formatDiagnostic(diag);
  consoleOutput.appendChild(div);
  consoleOutput.scrollTop = consoleOutput.scrollHeight;
}

function stopSession() {
  activeSession?.free();
  activeSession = null;
}

function handleResult(jsonStr) {
  const res = JSON.parse(jsonStr);
  if (res.output) {
    appendText(res.output);
  }
  if (res.stderr) {
    appendText(res.stderr, "console-stderr");
  }

  if (res.status === "compile_error") {
    stdinForm.classList.add("hidden");
    for (const err of res.errors) {
      appendError(err);
    }
    execMeta.textContent = `コンパイルエラー (${res.errors.length}件)`;
    stopSession();
  } else if (res.status === "runtime_error") {
    stdinForm.classList.add("hidden");
    appendError(res.error);
    execMeta.textContent = "実行時エラーで停止";
    stopSession();
  } else if (res.status === "waiting_input") {
    // `Scanner` などには、プロンプトがない（`System.out.print` で先に表示されている）
    stdinPrompt.textContent = res.prompt ?? ">";
    stdinEcho = res.prompt ?? "";
    stdinForm.classList.remove("hidden");
    stdinInput.value = "";
    stdinInput.focus();
    execMeta.textContent = "入力待ち...";
  } else if (res.status === "finished") {
    stdinForm.classList.add("hidden");
    const elapsed = (performance.now() - startTime).toFixed(1);
    execMeta.textContent = `完了 (${res.steps.toLocaleString()} ステップ / ${elapsed} ms)`;
    stopSession();
  }
}

function runProgram() {
  stopSession();
  clearConsole();
  files[activeFileIndex].code = editor.value;
  const maxSteps = Number(maxStepsInput.value) || 1_000_000;
  startTime = performance.now();
  const seed = Math.floor(Math.random() * 0xffffffff) >>> 0;
  if (files.length === 1) {
    activeSession = new DemitasseSession(files[0].code, maxSteps, seed);
  } else {
    const names = files.map((f) => f.name);
    const sources = files.map((f) => f.code);
    activeSession = DemitasseSession.from_files(names, sources, maxSteps, seed);
  }
  handleResult(activeSession.run());
}

runBtn.addEventListener("click", runProgram);
clearBtn.addEventListener("click", () => {
  stopSession();
  clearConsole();
});

stdinForm.addEventListener("submit", (e) => {
  e.preventDefault();
  if (!activeSession) return;
  const line = stdinInput.value;
  appendText(stdinEcho + line + "\n", "console-line-input");
  stdinForm.classList.add("hidden");
  handleResult(activeSession.provide_input(line));
});

// 入力の終わり（`while (sc.hasNext())` などを終わらせる）。端末と同じ Ctrl+D でもよい
function endInput() {
  if (!activeSession) return;
  stdinForm.classList.add("hidden");
  handleResult(activeSession.provide_eof());
}
stdinEofBtn.addEventListener("click", endInput);
stdinInput.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.key === "d") {
    e.preventDefault();
    endInput();
  }
});

async function boot() {
  try {
    await init();
    wasmStatus.textContent = "";
    runBtn.disabled = false;
  } catch (err) {
    wasmStatus.textContent = "Wasm 読み込み失敗";
    wasmStatus.classList.add("error");
    appendError({
      label: "初期化エラー",
      line: 0,
      column: 0,
      message:
        "Wasm モジュール (./pkg/demitasse_wasm.js) を読み込めませんでした。`wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg` を実行し、ローカル HTTP サーバ経由で開いてください。\n詳細: " +
        String(err),
    });
  }
}

showVersion();
renderSampleList();
openFromHash();
boot();
