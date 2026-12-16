import type { flow as source } from "../en/flow.ts";

export const flow: Record<keyof typeof source, string> = {
    "flow.state.waiting": "待命",
    "flow.state.active": "進行中",
    "flow.state.ok": "正常",
    "flow.state.failed": "卡在這裡",
    "flow.you": "你的瀏覽器",
    "flow.linkWeb": "加密的 WebSocket",
    "flow.linkTunnel": "反向 SSH 通道",
    "flow.signedIn": "已登入",
    "flow.ready": "就緒",
    "flow.online": "線上",
    "flow.offline": "離線",
};
