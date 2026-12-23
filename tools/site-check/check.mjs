#!/usr/bin/env node
// サイト（web/）に載せているコードを JDK 25 と Wasm の両方で実行し、次のことを確かめる。
// - サンプルが、JDK 25 と同じ結果になる
// - 「対応状況」ページの status と、記録してある JDK 25 の結果（web/data/expected.js）が、実際と合っている
//
// 使い方:
//   wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg
//   node tools/site-check/check.mjs            # 確かめる
//   node tools/site-check/check.mjs --update   # web/data/expected.js を作り直す
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { availableParallelism, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compareOutcomes, toOutcome } from "../../web/compare.js";
import { FEATURE_GROUPS } from "../../web/data/features.js";
import { SAMPLE_GROUPS } from "../../web/data/samples.js";

const WEB = resolve(fileURLToPath(import.meta.url), "../../../web");
const EXPECTED = join(WEB, "data/expected.js");
const MAX_STEPS = 1_000_000;

function exec(command, args, cwd, input = "") {
  return new Promise((done, fail) => {
    const child = spawn(command, args, { cwd, timeout: 60_000 });
    const out = [];
    const err = [];
    child.stdout.on("data", (d) => out.push(d));
    child.stderr.on("data", (d) => err.push(d));
    child.stdin.on("error", () => {}); // 標準入力を読まずに終わるプログラム
    child.on("error", fail);
    child.on("close", (code) => done({ code, out: Buffer.concat(out).toString(), err: Buffer.concat(err).toString() }));
    child.stdin.end(input);
  });
}

async function runJdk({ files, stdin }) {
  const dir = await mkdtemp(join(tmpdir(), "demitasse-site-"));
  try {
    for (const f of files) await writeFile(join(dir, f.name), f.code);
    const names = files.map((f) => f.name);
    const javac = await exec("javac", ["-J-Duser.language=ja", "-J-Dstderr.encoding=UTF-8", "-encoding", "UTF-8", ...names], dir);
    if (javac.code !== 0) return { status: "compile_error", output: "", error: javac.err.trimEnd() };
    const encodings = ["stdin", "stdout", "stderr"].map((name) => `-D${name}.encoding=UTF-8`);
    // スタックの既定の大きさは環境によって違うので、深い再帰のために大きくする
    const java = await exec("java", ["-Xss16m", "-Duser.language=ja", "-Duser.country=JP", ...encodings, "-cp", dir, "Main"], dir, stdin);
    // スタックトレースの「at …」の行は、環境によって変わるので省く
    const error = java.err.replace(/^\t(at |\.\.\. ).*\n?/gm, "");
    const thrown = error.match(/^Exception in thread "[^"]*" ([\w.$]+)/m);
    if (java.code === 0) return { status: "finished", output: java.out, error };
    return { status: "runtime_error", output: java.out, exception: thrown?.[1].split(/[.$]/).pop(), error };
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

function runWasm({ files, stdin }, DemitasseSession) {
  const [names, sources] = [files.map((f) => f.name), files.map((f) => f.code)];
  const session = DemitasseSession.from_files(names, sources, MAX_STEPS, null);
  try {
    return toOutcome(JSON.parse(session.run_with_stdin(stdin ?? "")));
  } finally {
    session.free();
  }
}

async function runAll(cases) {
  const results = new Map();
  const queue = [...cases];
  const lane = async () => {
    for (let c = queue.shift(); c; c = queue.shift()) results.set(c.id, await runJdk(c));
  };
  await Promise.all(Array.from({ length: Math.min(6, availableParallelism()) }, lane));
  return results;
}

const { initSync, DemitasseSession } = await import(join(WEB, "pkg/demitasse_wasm.js"));
initSync({ module: await readFile(join(WEB, "pkg/demitasse_wasm_bg.wasm")) });

const samples = SAMPLE_GROUPS.flatMap((g) => g.samples);
const features = FEATURE_GROUPS.flatMap((g) => g.features).map((f) => ({
  ...f,
  files: [{ name: "Main.java", code: f.code }],
}));
const jdk = await runAll([...samples.filter((s) => !s.endless), ...features]);
const problems = [];

for (const s of samples) {
  const actual = runWasm(s, DemitasseSession);
  if (s.endless) {
    if (actual.exception !== "StepLimitExceeded") problems.push(`${s.id}: 上限で止まりません`);
    continue;
  }
  const expected = jdk.get(s.id);
  const isSame = s.random ? expected.status === actual.status : compareOutcomes(expected, actual) === "ok";
  if (!isSame) problems.push(`サンプル ${s.id}:\n  JDK ${JSON.stringify(expected)}\n  Demitasse ${JSON.stringify(actual)}`);
}
for (const f of features) {
  const [expected, actual] = [jdk.get(f.id), runWasm(f, DemitasseSession)];
  const status = compareOutcomes(expected, actual);
  if (status !== f.status) {
    problems.push(`対応状況 ${f.id}: status は ${f.status} ですが、実際は ${status} です\n  JDK ${JSON.stringify(expected)}\n  Demitasse ${JSON.stringify(actual)}`);
  }
}

const record = Object.fromEntries(features.map((f) => [f.id, jdk.get(f.id)]));
const text =
  "// JDK 25 で実行した結果。tools/site-check/check.mjs --update で作る（手で書き換えない）\n" +
  `export const EXPECTED = ${JSON.stringify(record, null, 2)};\n`;
if (process.argv.includes("--update")) {
  await writeFile(EXPECTED, text);
} else if ((await readFile(EXPECTED, "utf8").catch(() => "")) !== text) {
  problems.push("web/data/expected.js が古くなっています。--update を付けて作り直してください");
}

for (const p of problems) console.log(p);
console.log(`サンプル ${samples.length}件、対応状況 ${features.length}件、問題 ${problems.length}件`);
process.exitCode = problems.length === 0 ? 0 : 1;
