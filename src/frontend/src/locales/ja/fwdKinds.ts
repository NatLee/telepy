import type { fwdKinds as source } from "../en/fwdKinds.ts";

export const fwdKinds: Record<keyof typeof source, string> = {
    "fwdKinds.title": "接続はどちら向き？",
    "fwdKinds.local": "デバイス側のポートにつなぐ",
    "fwdKinds.localWhat": "ここで localhost:{local} を開くと、デバイスが {host}:{port} に接続します。",
    "fwdKinds.remote": "自分のポートをデバイスに貸す",
    "fwdKinds.remoteWhat": "デバイス上で localhost:{remote} を開くと、あなたのコンピューターの localhost:{local} に届きます。",
    "fwdKinds.socks": "すべてデバイス経由で",
    "fwdKinds.socksWhat": "ブラウザーが localhost:{local} を SOCKS プロキシとして使い、どのアドレスにもデバイスが接続します。",
    "fwdKinds.you": "あなたのコンピューター",
    "fwdKinds.browser": "ブラウザー",
    "fwdKinds.device": "デバイス",
    "fwdKinds.anywhere": "任意のアドレス",
    "fwdKinds.starts": "ここから",
};
