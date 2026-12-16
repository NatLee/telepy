import type { notFound as source } from "../en/notFound.ts";

export const notFound: Record<keyof typeof source, string> = {
    "notFound.title": "這條通道通往虛無",
    "notFound.body": "Tapi 沿著這條通道一路飄到底，什麼都沒有。可能是連結打錯了，或這個頁面已經搬走。",
    "notFound.path": "{path} 這裡什麼都沒有",
    "notFound.home": "回到 Telepy",
};
