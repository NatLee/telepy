import type { appName as source } from "../en/appName.ts";

export const appName: Record<keyof typeof source, string> = {
    "appName.title": "App 名稱",
    "appName.description": "裝成 App 後在主畫面、Dock 或工作列上的名字，也是通知的標題。有人同時用好幾台 Telepy 時，選網域或自訂名稱比較分得出來。",
    "appName.mode.telepy": "Telepy",
    "appName.mode.domain": "網域",
    "appName.mode.custom": "自訂名稱",
    "appName.domainHint": "使用這個網站的網址：{host}。",
    "appName.customLabel": "名稱",
    "appName.customPlaceholder": "例如：實驗室伺服器",
    "appName.longHint": "主畫面通常只顯示前 {n} 個字。",
    "appName.problem.tooLong": "最多 {max} 個字。",
    "appName.problem.control": "請用一般文字。",
    "appName.problem.empty": "打好名稱再儲存，或改選 Telepy、網域。",
    "appName.previewHome": "主畫面",
    "appName.previewNotify": "通知",
    "appName.note": "這個名稱誰都看得到，不用登入。已經裝好的 App 會在瀏覽器下次檢查時換成新名稱（Chrome 大約一天一次）；iPhone 與 iPad 要重新加入主畫面。",
};
