import type { api as source } from "../en/api.ts";

export const api: Record<keyof typeof source, string> = {
    // ── API エラー / API errors ────────────────────────────────────
    "api.requestFailed": "リクエストに失敗しました。",
    "api.serverUnavailable": "サーバーが一時的に利用できません（{status}）。バックエンドが起動中の可能性があります。しばらくしてからもう一度お試しください。",
    "api.serverError": "サーバーエラー（{status}）。しばらくしてからもう一度お試しください。",
    "api.cannotReach": "サーバーに接続できません。ネットワーク接続を確認してください。",
    "api.cutNoResult": "応答が届く前に接続が切れ、その後も結果が届きませんでした。ページを再読み込みして状況を確認してください。",
    "api.unexpectedError": "予期しないエラーが発生しました。",
};
