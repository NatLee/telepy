import type { proxyUrl as source } from "../en/proxyUrl.ts";

export const proxyUrl: Record<keyof typeof source, string> = {
    "proxyUrl.placeholder": "https://proxy.example.com:8444",
    "proxyUrl.clear": "只用網頁位址",
    "proxyUrl.problem": "請輸入像 https://proxy.example.com:8444 的位址（不含路徑、不含帳號），或留白。",
    "proxyUrl.unavailable": "現在讀不到代理的位址。",
    "proxyUrl.row.web": "網頁",
    "proxyUrl.row.proxy": "代理",
    "proxyUrl.who.web": "telepy proxy、app",
    "proxyUrl.who.proxy": "有代理設定的程式",
    "proxyUrl.state.always": "永遠可用",
    "proxyUrl.state.listening": "運作中",
    "proxyUrl.state.notListening": "port 沒開",
    "proxyUrl.state.sameAsWeb": "跟網頁一樣",
    "proxyUrl.verdict.webOnly": "多數人不用設：telepy proxy 會在自己的電腦上把網頁位址變成一般的代理。只有程式要直接連 Telepy 時才需要這個位址。",
    "proxyUrl.verdict.ready": "程式可以把這個位址填進代理設定，帳號填通道、密碼填 token。網頁位址那條路照樣可用。",
    "proxyUrl.verdict.portClosed": "位址存好了，但代理的 port 沒開，所以那裡還沒有東西在聽。請在 .env 設 PROXY_PORT 後重啟；在那之前裝置代理走網頁位址。",
};
