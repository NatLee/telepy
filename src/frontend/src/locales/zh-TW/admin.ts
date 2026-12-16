import type { admin as source } from "../en/admin.ts";

export const admin: Record<keyof typeof source, string> = {
    "admin.onlyTitle": "僅限管理員",
    "admin.only": "這一頁是全站的紀錄，只有管理員能打開。你自己的在你的頁面。",
    "admin.mineNote": "這裡只有你自己的紀錄，和其他人看到的一樣。全站的紀錄在管理區：",
};
