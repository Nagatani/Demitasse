/** ヘッダーに、動いている Demitasse のバージョンを表示する。読み込めないときは何も表示しない */
export async function showVersion() {
  try {
    const response = await fetch(new URL("./pkg/package.json", import.meta.url));
    if (!response.ok) return;
    const { version } = await response.json();
    document.getElementById("version").textContent = `v${version}`;
  } catch {
    // バージョンが出なくても、ほかの機能には影響しない
  }
}
