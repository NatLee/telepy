import type { notify as source } from "../en/notify.ts";

export const notify: Record<keyof typeof source, string> = {
    // ── 桌面通知 / Desktop notifications ──
    "notify.offline": "{name} がオフラインになりました。",
    "notify.online": "{name} がオンラインに戻りました。",
    "notify.degraded": "{name} は接続中ですが、SSH サーバーが応答しません。",

    "notify.commandApproval": "{user} が {name} で {command} を実行しようとしています。",

    "notify.commandApprovalHidden": "{user} が {name} でコマンドを実行しようとしています。内容は Telepy で確認できます。",
};
