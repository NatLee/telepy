import type { eggs as source } from "../en/eggs.ts";

export const eggs: Record<keyof typeof source, string> = {
    "eggs.tapiLabel": "Telepy 的小幽靈 Tapi",
    "eggs.found.title": "被你找到了！",
    "eggs.found.body": "我是 Tapi，每條通道我都飄過去幫你顧著。",
    "eggs.lunarNewYear": "新年快樂，柿柿如意！",
    "eggs.birthday": "Telepy 今天 {age} 歲了，謝謝你一路陪著！",
    "eggs.nextToIt": "你是坐在它旁邊嗎？",
    "eggs.sandwich.okay": "好的。",
    "eggs.sandwich.makeItYourself": "什麼？自己做。",
    "eggs.console.hi": "嗨，我是 Tapi，在 Telepy 通道裡飄來飄去的小幽靈。",
    "eggs.console.source": "好奇它怎麼做的？Telepy 是開源的（AGPL-3.0）：{url}",
    "eggs.console.cli": "比較喜歡終端機？裝上 telepy CLI，試試 `telepy dig`。",

    "eggs.found.unlocked": "解鎖了「你的 Tapi」：偏好設定 → 一般 → 關於 Telepy。",
    "eggs.found.banked": "片尾名單還留了禮物給你：我可以每天換一種顏色。",
    "eggs.peek.label": "Tapi 在探頭——抓住它！",
    "eggs.peek.caught": "被你抓到了！",
    "eggs.peek.body": "我只是來看看你的通道，這就走～",
    "eggs.cheer.title": "你的通道通了！",
    "eggs.cheer.body": "我會不時從裡面飄過去，幫你看著。",
    "eggs.search.tapi": "Tapi 聽到了——看看畫面最下面。",
    "eggs.halloween": "萬聖節快樂——Tapi 扮成了幽靈。",
};
