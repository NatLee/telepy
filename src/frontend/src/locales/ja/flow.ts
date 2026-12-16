import type { flow as source } from "../en/flow.ts";

export const flow: Record<keyof typeof source, string> = {
    "flow.state.waiting": "待機中",
    "flow.state.active": "処理中",
    "flow.state.ok": "正常",
    "flow.state.failed": "ここで停止",
    "flow.you": "あなたのブラウザー",
    "flow.linkWeb": "暗号化された WebSocket",
    "flow.linkTunnel": "リバース SSH トンネル",
    "flow.signedIn": "サインイン済み",
    "flow.ready": "準備完了",
    "flow.online": "オンライン",
    "flow.offline": "オフライン",
};
