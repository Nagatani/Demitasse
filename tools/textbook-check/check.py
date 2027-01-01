#!/usr/bin/env python3
"""入門書のコードを JDK 25 と Demitasse で実行し、結果を比べる。

使い方:
    cargo build --release -p demitasse-cli
    python3 tools/textbook-check/check.py path/to/techbook-java-primer
"""
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CLI = os.path.join(ROOT, "target", "release", "demitasse-cli")
LAST_CHAPTER = 14
# Demitasse の既定に合わせた設定
JAVA_OPTIONS = ["-Dstdout.encoding=UTF-8", "-Dstdin.encoding=UTF-8", "-Duser.language=ja", "-Duser.country=JP"]
# `Scanner` や `IO.readln` に渡す入力
STDIN = "5\n3\n太郎\n20\n1\n2\n4\n10\nabc\n7\n0\n" * 3
# 対応しないと決めたもの（ディレクトリの末尾、理由）
SKIPPED = {
    "exercises/chapter02/challenge": "乱数を使うので、実行するたびに結果が変わる",
    "sample-code/chapter06/06-02": "Thread",
    "sample-code/chapter11/11-11": "Thread",
    "sample-code/chapter11/11-12": "ExecutorService",
    "sample-code/chapter14/14-04": "対応していない文字コード（Shift_JIS）",
    "sample-code/chapter14/14-08": "GUI（JFileChooser）",
    "exercises/chapter14/advanced/task2-encoding": "対応していない文字コード（Windows-31J）",
    "exercises/chapter14/challenge": "シリアライズ（ObjectOutputStream）",
    "sample-code/chapter13/13-08": "乱数を使うので、実行するたびに結果が変わる",
}


def run(command, cwd=None, stdin="", timeout=60):
    try:
        p = subprocess.run(command, cwd=cwd, input=stdin, capture_output=True, text=True, encoding="utf-8", timeout=timeout)
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired:
        return 99, "", "時間切れ"


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def code_of(path):
    """コメントと文字列の中身を取り除いたソース"""
    pattern = r'"""[\s\S]*?"""|"(?:\\.|[^"\\\n])*"|/\*[\s\S]*?\*/|//[^\n]*'
    return re.sub(pattern, lambda m: '""' if m.group().startswith('"') else "", read(path))


def main_class(path):
    """`main` を持つ、一番外側のクラスの名前。なければ None"""
    code = code_of(path)
    main = re.search(r"\bvoid\s+main\s*\(", code)
    if not main:
        return None
    name = os.path.basename(path)[:-5]
    for m in re.finditer(r"\b(?:class|record|enum|interface)\s+(\w+)", code[: main.start()]):
        before = code[: m.start()]
        if before.count("{") == before.count("}"):
            name = m.group(1)
    package = re.search(r"^\s*package\s+([\w.]+)\s*;", code, re.M)
    return f"{package.group(1)}.{name}" if package else name


def run_demitasse(files, main):
    """`main` を持つファイルが複数あれば、`main` のほかは名前を変えて実行する"""
    with tempfile.TemporaryDirectory() as tmp:
        copies = []
        for path in files:
            source = read(path)
            if main and path != main:
                source = re.sub(r"\bvoid(\s+)main(\s*\()", r"void\1main_\2", source)
            copies.append(os.path.join(tmp, os.path.basename(path)))
            with open(copies[-1], "w", encoding="utf-8") as f:
                f.write(source)
        return run([CLI, "--locale", "ja-JP"] + copies, stdin=STDIN)


def check(unit):
    name, files = unit
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        code, _, _ = run(["javac", "-encoding", "UTF-8", "-d", tmp] + files)
        mains = [(f, c) for f in files if (c := main_class(f))]
        if code != 0 or not mains:
            exit_code, _, err = run_demitasse(files, None)
            only_main_missing = err.count("エラー]") == 1 and "エントリポイント" in err
            is_accepted = exit_code == 0 or only_main_missing
            return [(name, "（コンパイル）", is_accepted == (code == 0), err)]
        for path, cls in mains:
            expected = run(["java", *JAVA_OPTIONS, "-cp", tmp, cls], cwd=tmp, stdin=STDIN)
            actual = run_demitasse(files, path)
            is_same = expected[1] == actual[1] and (expected[0] == 0) == (actual[0] == 0)
            detail = actual[2]
            if not detail and not is_same:
                pairs = zip(expected[1].splitlines(), actual[1].splitlines())
                detail = next((f"JDK: {a} / Demitasse: {b}" for a, b in pairs if a != b), "出力の行数が違います")
            results.append((name, os.path.basename(path), is_same, detail))
    return results


def main():
    if len(sys.argv) != 2 or not os.path.isdir(sys.argv[1]):
        sys.exit(__doc__)
    if not os.path.exists(CLI):
        sys.exit("先に cargo build --release -p demitasse-cli を実行してください")
    book, units, skipped = os.path.abspath(sys.argv[1]), [], []
    for top in ("sample-code", "exercises"):
        for chapter in range(1, LAST_CHAPTER + 1):
            for folder, _, names in sorted(os.walk(os.path.join(book, top, f"chapter{chapter:02d}"))):
                files = sorted(os.path.join(folder, n) for n in names if n.endswith(".java"))
                name = os.path.relpath(folder, book).replace(os.sep, "/")
                if files:
                    (skipped if name in SKIPPED else units).append((name, files))
    if not units:
        sys.exit("入門書のコードが見つかりません")
    with ThreadPoolExecutor(min(6, os.cpu_count() or 1)) as pool:
        results = [r for rs in pool.map(check, units) for r in rs]
    failed = [r for r in results if not r[2]]
    for name, target, _, detail in failed:
        print(f"違い: {name} {target}\n    {detail.strip()[:300]}")
    print(f"一致 {len(results) - len(failed)} / {len(results)}（対象外 {len(skipped)} フォルダー）")
    sys.exit(1 if failed else 0)


main()
