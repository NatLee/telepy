import type { impact as source } from "../en/impact.ts";

export const impact: Record<keyof typeof source, string> = {
    "impact.previewFailed": "この変更の影響を確認できませんでした",

    "impact.nothing": "この変更で誰のアクセスも変わりません。",
    "impact.willGain": "アクセスを得る：{count} 人",
    "impact.willLose": "アクセスを失う：{count} 人",
    "impact.willChange": "権限が変わる：{count} 人",
    "impact.across": "トンネル {count} 本",
    "impact.sharesEnd": "{count} 件のグループ共有が終わる",
    "impact.lose": "アクセスを失う",
    "impact.gain": "アクセスを得る",
    "impact.changed": "権限が変わる",
    "impact.from": "{when} から",
    "impact.until": "{when} まで",
    "impact.more": "+{count}",
    "impact.othersKeep": "アクセスがまったく変わらない人は表示されません。アクセスを失う人の開いているセッションは終了します。",
};
