#!/usr/bin/env node
// 同じ Java ソースを JDK 25（javac / java）と Demitasse の Wasm の両方にかけ、
// コンパイル可否・実行結果の違いを一覧にするツール。使い方は README.md を参照。
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, readdir, rm, stat, writeFile } from "node:fs/promises";
import { availableParallelism, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SELF = fileURLToPath(import.meta.url);
const PKG = resolve(dirname(SELF), "../../web/pkg");
const TIMEOUT_MS = 30_000;
const MAX_STEPS = 50_000_000;

const LABELS = {
  same: "一致",
  jdk_only: "JDK では通るのに Demitasse でコンパイルエラー",
  wasm_only: "JDK ではコンパイルエラーなのに Demitasse で通る",
  runtime: "実行結果（出力・例外・終了コード）が違う",
  crash: "Wasm の異常終了またはタイムアウト",
  jdk_timeout: "JDK 側のタイムアウト（比較できず）",
};

function exec(cmd, args, { cwd, input = "" } = {}) {
  return new Promise((done, fail) => {
    const child = spawn(cmd, args, { cwd });
    const out = [];
    const err = [];
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill("SIGKILL");
    }, TIMEOUT_MS);
    child.stdout.on("data", (d) => out.push(d));
    child.stderr.on("data", (d) => err.push(d));
    child.stdin.on("error", () => {}); // 標準入力を読まずに終わるプログラムの EPIPE
    child.on("error", (e) => {
      clearTimeout(timer);
      fail(e);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      done({
        code,
        timedOut,
        stdout: Buffer.concat(out).toString("utf8"),
        stderr: Buffer.concat(err).toString("utf8"),
      });
    });
    child.stdin.end(input);
  });
}

async function runJdk(source, input) {
  const dir = await mkdtemp(join(tmpdir(), "demitasse-jdk-diff-"));
  try {
    await writeFile(join(dir, "Main.java"), source);
    const javac = await exec(
      "javac",
      ["-J-Duser.language=en", "-encoding", "UTF-8", "-Xlint:none", "Main.java"],
      { cwd: dir },
    );
    if (javac.timedOut) return { status: "timeout" };
    if (javac.code !== 0) return { status: "compile_error", detail: javac.stderr.trim() };
    const java = await exec(
      "java",
      [
        "-Xss16m",
        "-Duser.language=ja",
        "-Duser.country=JP",
        "-Dstdin.encoding=UTF-8",
        "-Dstdout.encoding=UTF-8",
        "-Dstderr.encoding=UTF-8",
        "-cp",
        dir,
        "Main",
      ],
      { cwd: dir, input },
    );
    if (java.timedOut) return { status: "timeout" };
    const thrown = java.stderr.match(/^Exception in thread "[^"]*" ([\w.$]+)/m);
    if (java.code !== 0 && thrown) {
      return {
        status: "runtime_error",
        output: java.stdout,
        exception: thrown[1].split(/[.$]/).pop(),
        detail: java.stderr.trim(),
      };
    }
    return {
      status: "finished",
      output: java.stdout,
      exitCode: java.code,
      detail: java.stderr.trim(),
    };
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

// Wasm が panic するとインスタンスを再利用できないため、1 ケースごとに子プロセスで実行する。
async function runWasm(file, inputFile) {
  const child = await exec(process.execPath, [SELF, "--worker", file, inputFile ?? ""]);
  if (child.timedOut) return { status: "timeout" };
  if (child.code !== 0) return { status: "crash", detail: child.stderr.trim() };
  const r = JSON.parse(child.stdout);
  if (r.status === "compile_error") {
    return {
      status: r.status,
      detail: r.errors.map((e) => `${e.line}:${e.column} ${e.label}: ${e.message}`).join("\n"),
    };
  }
  if (r.status === "runtime_error") {
    return {
      status: r.status,
      output: r.output,
      exception: r.error.exception,
      detail: `${r.error.line}:${r.error.column} ${r.error.exception}: ${r.error.message}`,
    };
  }
  return { status: r.status, output: r.output, exitCode: r.exit_code, detail: r.stderr };
}

async function worker(file, inputFile) {
  const { initSync, DemitasseSession } = await import(join(PKG, "demitasse_wasm.js"));
  initSync({ module: await readFile(join(PKG, "demitasse_wasm_bg.wasm")) });
  const source = await readFile(file, "utf8");
  const input = inputFile ? await readFile(inputFile, "utf8") : "";
  const session = new DemitasseSession(source, MAX_STEPS, null);
  process.stdout.write(session.run_with_stdin(input));
}

function classify(jdk, wasm) {
  if (jdk.status === "timeout") return "jdk_timeout";
  if (wasm.status === "timeout" || wasm.status === "crash") return "crash";
  if (jdk.status === "compile_error") return wasm.status === "compile_error" ? "same" : "wasm_only";
  if (wasm.status === "compile_error") return "jdk_only";
  const same = ["status", "output", "exception", "exitCode"].every((k) => jdk[k] === wasm[k]);
  return same ? "same" : "runtime";
}

async function collect(path) {
  if (!(await stat(path)).isDirectory()) return [resolve(path)];
  const entries = await readdir(path, { recursive: true });
  return entries
    .filter((name) => name.endsWith(".java"))
    .sort()
    .map((name) => resolve(path, name));
}

async function compare(file) {
  const inputFile = file.replace(/\.java$/, ".in");
  const hasInput = existsSync(inputFile);
  const source = await readFile(file, "utf8");
  const input = hasInput ? await readFile(inputFile, "utf8") : "";
  const [jdk, wasm] = await Promise.all([
    runJdk(source, input),
    runWasm(file, hasInput ? inputFile : null),
  ]);
  return { file, result: classify(jdk, wasm), jdk, wasm };
}

function describe(name, r) {
  const lines = [`  [${name}] ${r.status}${r.exitCode ? ` (exit ${r.exitCode})` : ""}`];
  if (r.output) lines.push(`    出力: ${JSON.stringify(r.output)}`);
  if (r.detail) lines.push(...r.detail.split("\n").map((l) => `    ${l}`));
  return lines.join("\n");
}

async function main(args) {
  const json = args.includes("--json");
  const paths = args.filter((a) => a !== "--json");
  if (paths.length === 0 || paths.some((p) => p.startsWith("-"))) {
    console.error("使い方: node tools/jdk-diff/compare.mjs [--json] <.java ファイルまたはディレクトリ>...");
    return 2;
  }
  if (!existsSync(join(PKG, "demitasse_wasm_bg.wasm"))) {
    console.error(
      "web/pkg がありません。先に次を実行してください:\n" +
        "  wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg",
    );
    return 2;
  }
  const version = await exec("javac", ["-version"]).catch(() => null);
  if (!version || !/^javac 25\b/.test(version.stdout + version.stderr)) {
    console.error("JDK 25 の javac が PATH に必要です");
    return 2;
  }

  const files = (await Promise.all(paths.map(collect))).flat();
  if (files.length === 0) {
    console.error(".java ファイルが見つかりません");
    return 2;
  }
  const results = new Array(files.length);
  let next = 0;
  const lane = async () => {
    while (next < files.length) {
      const i = next++;
      results[i] = await compare(files[i]);
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, availableParallelism() >> 1) }, lane));

  if (json) {
    console.log(JSON.stringify(results, null, 2));
  } else {
    for (const r of results.filter((r) => r.result !== "same")) {
      console.log(`■ ${basename(r.file)}: ${LABELS[r.result]}`);
      console.log(describe("JDK", r.jdk));
      console.log(describe("Wasm", r.wasm));
      console.log();
    }
    for (const [key, label] of Object.entries(LABELS)) {
      const n = results.filter((r) => r.result === key).length;
      if (n > 0 || key === "same") console.log(`${label}: ${n} 件`);
    }
  }
  return results.every((r) => r.result === "same") ? 0 : 1;
}

if (process.argv[2] === "--worker") {
  await worker(process.argv[3], process.argv[4]);
} else {
  process.exitCode = await main(process.argv.slice(2));
}
