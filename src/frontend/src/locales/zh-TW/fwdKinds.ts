import type { fwdKinds as source } from "../en/fwdKinds.ts";

export const fwdKinds: Record<keyof typeof source, string> = {
    "fwdKinds.title": "連線往哪個方向？",
    "fwdKinds.local": "連到裝置那邊的埠",
    "fwdKinds.localWhat": "你在這台電腦打開 localhost:{local}，裝置再接到 {host}:{port}。",
    "fwdKinds.remote": "把你的埠借給裝置",
    "fwdKinds.remoteWhat": "裝置上的程式打開 localhost:{remote}，連線會到你電腦的 localhost:{local}。",
    "fwdKinds.socks": "所有連線都經過裝置",
    "fwdKinds.socksWhat": "瀏覽器把 localhost:{local} 當 SOCKS 代理，每個網址都由裝置去連。",
    "fwdKinds.you": "你的電腦",
    "fwdKinds.browser": "你的瀏覽器",
    "fwdKinds.device": "裝置",
    "fwdKinds.anywhere": "任何網址",
    "fwdKinds.starts": "從這裡開始",
};
