import type { impact as source } from "../en/impact.ts";

export const impact: Record<keyof typeof source, string> = {
    "impact.previewFailed": "この変更の影響を確認できませんでした",

    "impact.nothing": "この変更でトンネルを得たり失ったりする人はいません。",
    "impact.summary": "{gain} 人がアクセスを得て、{lose} 人が失います（トンネル {tunnels} 本）。",
    "impact.sharesEnd": "{count} 件のグループ共有が終わります。",
    "impact.lose": "アクセスを失う",
    "impact.gain": "アクセスを得る",
    "impact.more": "+{count}",
    "impact.othersKeep": "別の方法（個別の共有や別のグループ）でトンネルを使い続ける人は表示されません。アクセスを失う人の開いているセッションは終了します。",
};
