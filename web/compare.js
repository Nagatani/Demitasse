// Demitasse の結果を、JDK 25 で記録した結果と比べる。画面と tools/site-check/check.mjs の両方で使う。

/** `session.run()` などが返した JSON を、JDK の記録と同じ形にする */
export function toOutcome(result) {
  if (result.status === "compile_error") {
    return { status: "compile_error", output: "", error: result.errors.map(formatDiagnostic).join("\n") };
  }
  if (result.status === "runtime_error") {
    return {
      status: "runtime_error",
      output: result.output,
      exception: result.error.exception,
      error: result.stderr + formatDiagnostic(result.error),
    };
  }
  return { status: result.status, output: result.output, error: result.stderr };
}

export function formatDiagnostic(diag) {
  const file = diag.file ? `${diag.file}: ` : "";
  const place = diag.line > 0 ? `${diag.line}行目 ${diag.column}列目: ` : "";
  return `[${diag.label}] ${file}${place}${diag.message}`;
}

/** "ok"（同じ） / "diff"（違う） / "ng"（JDK では動くが、コンパイルできない） */
export function compareOutcomes(jdk, demitasse) {
  if (demitasse.status === "compile_error") {
    return jdk.status === "compile_error" ? "ok" : "ng";
  }
  const isSame =
    jdk.status === demitasse.status && jdk.output === demitasse.output && jdk.exception === demitasse.exception;
  return isSame ? "ok" : "diff";
}
