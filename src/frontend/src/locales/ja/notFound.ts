import type { notFound as source } from "../en/notFound.ts";

export const notFound: Record<keyof typeof source, string> = {
    "notFound.title": "このトンネルはどこにも通じていません",
    "notFound.body": "Tapi がこのトンネルの奥までふわふわ進みましたが、行き止まりでした。リンクが間違っているか、ページが移動した可能性があります。",
    "notFound.path": "{path} には何もありません",
    "notFound.home": "Telepy に戻る",
};
