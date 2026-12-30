#!/usr/bin/env node
// 2つの版の Wasm で同じ Java プログラムを動かし、結果が変わったものを一覧にするツール。使い方は README.md を参照。
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Worker, isMainThread, parentPort, workerData } from "node:worker_threads";

const HERE = dirname(fileURLToPath(import.meta.url));
const SHARD = 400;
const SHOWN = 100;

/** `Dog@1b2c3d` のようなハッシュ値は、版によって変わる */
const withoutHashes = (text) => (text ?? "").replace(/@[0-9a-f]+/g, "@");

async function load(dir, copy) {
  const wasm = await import(`${pathToFileURL(join(dir, "demitasse_wasm.js")).href}?${copy}`);
  wasm.initSync({ module: readFileSync(join(dir, "demitasse_wasm_bg.wasm")) });
  return (source, input) => {
    try {
      const session = wasm.DemitasseSession.from_files(["Main.java"], [source], 0, 1);
      session.set_limits(3_000_000n, 5_000, 0, 1_048_576);
      session.set_locale("ja-JP");
      const result = JSON.parse(session.run_with_stdin(input));
      session.free();
      return result;
    } catch (e) {
      return { status: "crash", output: String(e) };
    }
  };
}

const errorsOf = (r) => new Map((r.errors ?? []).map((e) => [e.line, e.message]));
const summary = (r) => {
  const error = r.errors ? r.errors.map((e) => `${e.line}行目 ${e.message}`).join(" / ") : (r.error?.exception ?? "");
  return `${r.status} ${JSON.stringify(withoutHashes(r.output).slice(0, 80))} ${error.slice(0, 160)}`.trim();
};

/** 1つのプログラムを1件として比べる */
function compareProgram(before, after, [name, source, input = ""]) {
  const [a, b] = [before(source, input), after(source, input)];
  const key = (r) => JSON.stringify([r.status, withoutHashes(r.output), r.exit_code, r.error?.exception, r.error?.line, [...errorsOf(r)]]);
  return key(a) === key(b) ? [] : [{ name, source, input, before: summary(a), after: summary(b) }];
}

/** 1行を1件として比べる。どちらかでエラーになった行は、消してから動かし直す */
function compareLines(before, after, [name, source]) {
  const lines = source.split("\n");
  const changed = [];
  const note = (label, a, b) => changed.push({ name: `${name} ${label}`, source, input: "", before: a, after: b });
  for (let round = 0; round < 14; round++) {
    const code = lines.join("\n");
    const [a, b] = [before(code, ""), after(code, "")];
    const [x, y] = [errorsOf(a), errorsOf(b)];
    if (x.size + y.size === 0) {
      const [p, q] = [a, b].map((r) => withoutHashes(`${r.output}\n${r.status} ${r.error?.exception ?? ""}`).split("\n"));
      p.forEach((line, i) => line === q[i] || note("", line.slice(0, 120), String(q[i]).slice(0, 120)));
      break;
    }
    for (const n of new Set([...x.keys(), ...y.keys()])) {
      if (x.get(n) !== y.get(n)) note(lines[n - 1].trim().slice(0, 160), x.get(n) ?? "（エラーなし）", y.get(n) ?? "（エラーなし）");
      lines[n - 1] = "";
    }
  }
  return changed;
}

async function casesOf({ kind, file }) {
  return (await import(pathToFileURL(join(HERE, "suites", kind, file)).href)).default;
}

if (isMainThread) {
  const args = process.argv.slice(2);
  const at = args.indexOf("--out");
  const out = at < 0 ? null : resolve(args.splice(at, 2)[1] ?? "");
  if (args.length !== 2) {
    console.error("使い方: node tools/version-diff/compare.mjs [--out フォルダー] 前の版のフォルダー 新しい版のフォルダー");
    process.exit(2);
  }
  const jobs = [];
  let total = 0;
  for (const kind of ["programs", "lines"]) {
    const size = kind === "programs" ? SHARD : 20;
    for (const file of readdirSync(join(HERE, "suites", kind)).sort()) {
      const { length } = await casesOf({ kind, file });
      total += length;
      for (let from = 0; from < length; from += size) jobs.push({ kind, file, from, to: from + size });
    }
  }
  const changed = [];
  const workers = Math.max(1, Math.min(6, availableParallelism() - 2));
  await Promise.all(
    Array.from({ length: workers }, () =>
      new Promise((done, fail) => {
        const worker = new Worker(fileURLToPath(import.meta.url), { workerData: args.map((a) => resolve(a)) });
        const next = () => (jobs.length > 0 ? worker.postMessage(jobs.shift()) : worker.terminate().then(done));
        worker.on("message", (found) => {
          if (found) changed.push(...found);
          next();
        });
        worker.on("error", fail);
      }),
    ),
  );
  changed.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  for (const c of changed.slice(0, SHOWN)) console.log(`- ${c.name}\n    前: ${c.before}\n    後: ${c.after}`);
  if (changed.length > SHOWN) console.log(`（ほかに ${changed.length - SHOWN} 件）`);
  if (out && changed.length > 0) {
    mkdirSync(out, { recursive: true });
    for (const f of readdirSync(out).filter((f) => /^changed-\d+\.(java|in)$/.test(f))) rmSync(join(out, f));
    [...new Map(changed.map((c) => [c.source, c])).values()].forEach((c, i) => {
      const base = join(out, `changed-${String(i).padStart(4, "0")}`);
      writeFileSync(`${base}.java`, c.source);
      if (c.input) writeFileSync(`${base}.in`, c.input);
    });
  }
  console.log(`プログラム ${total} 本、結果が変わったもの ${changed.length} 件`);
} else {
  const [before, after] = [await load(workerData[0], "before"), await load(workerData[1], "after")];
  const loaded = new Map();
  parentPort.on("message", async (job) => {
    const id = `${job.kind}/${job.file}`;
    if (!loaded.has(id)) loaded.set(id, await casesOf(job));
    const compare = job.kind === "programs" ? compareProgram : compareLines;
    const found = loaded.get(id).slice(job.from, job.to).flatMap((c) => compare(before, after, c));
    parentPort.postMessage(found.map((c) => ({ ...c, name: `${job.file.replace(".mjs", "")}/${c.name}` })));
  });
  parentPort.postMessage(null);
}
