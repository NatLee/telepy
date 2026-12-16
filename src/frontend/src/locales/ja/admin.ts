import type { admin as source } from "../en/admin.ts";

export const admin: Record<keyof typeof source, string> = {
    "admin.onlyTitle": "管理者のみ",
    "admin.only": "このページはサイト全体の記録なので、管理者だけが開けます。自分の記録は自分のページにあります。",
    "admin.mineNote": "ここに表示されるのは、他の人と同じく自分の記録だけです。サイト全体の記録は管理セクションにあります：",
};
