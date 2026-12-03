// 繪製前先把 <html lang>、主題 class 與顯示大小設好(語言:cookie → 瀏覽器語言;主題:localStorage →
// 系統偏好;顯示大小:localStorage → <html> font-size)。避免 dark 模式白屏閃爍、錯誤的 lang 與版面跳動。
// 必須是同步 inline script。
// Pre-paint bootstrap: set <html lang> (cookie → browser language), the theme class (localStorage →
// system preference) and the display scale (localStorage → root font-size) before first paint, so
// there is no flash of the wrong theme, language or size. Must be a synchronous inline script.
//
// 這段是每一頁唯一自己寫的 inline script；CSP 的 script-src 靠它的雜湊放行（lib/csp.ts、src/proxy.ts），所以它
// 必須是固定字串，不能內插任何每個請求不同的值。
// This is the one inline script the app writes itself. The CSP's script-src lets it through by hash (lib/csp.ts,
// src/proxy.ts), so it has to stay a fixed string: never interpolate a per-request value into it.
export const BOOTSTRAP_SCRIPT = `
(function () {
  try {
    var m = document.cookie.match(/(?:^|; )telepy\\.language=([^;]*)/);
    var pref = m ? m[1] : "auto";
    var lang = pref;
    if (pref === "auto" || ["en", "zh-TW", "ja"].indexOf(pref) < 0) {
      var nav = (navigator.languages && navigator.languages[0]) || navigator.language || "en";
      nav = nav.toLowerCase();
      lang = nav.indexOf("zh") === 0 ? "zh-TW" : nav.indexOf("ja") === 0 ? "ja" : "en";
    }
    document.documentElement.lang = lang;
    var theme = localStorage.getItem("telepy.theme") || "system";
    var dark = theme === "dark" || (theme !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
    document.documentElement.classList.toggle("dark", dark);
    // 視窗標題列 / 狀態列的顏色(lib/userPrefs.ts 的 THEME_COLORS)。/ The title / status bar colour (THEME_COLORS).
    var meta = document.createElement("meta");
    meta.name = "theme-color";
    meta.content = dark ? "#110f0d" : "#fbf9f8";
    document.head.appendChild(meta);
    // 顯示大小(lib/userPrefs.ts 的 UI_SCALE_*):85–130%,100 = 預設不設。/ Display scale, 85–130%.
    var scale = parseInt(localStorage.getItem("telepy.uiScale") || "", 10);
    if (scale >= 85 && scale <= 130 && scale !== 100) document.documentElement.style.fontSize = scale + "%";
  } catch (e) { }
})();
`;
