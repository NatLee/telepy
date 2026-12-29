import type { tunnelActions as source } from "../en/tunnelActions.ts";

export const tunnelActions: Record<keyof typeof source, string> = {
    // ── Tunnel 動作選單 / Tunnel actions ───────────────────────────
    "tunnelActions.aria": "通道操作",
    "tunnelActions.logs": "日誌",
    "tunnelActions.targetServerUsers": "目標主機使用者",
    "tunnelActions.viewTargetUsers": "檢視目標主機使用者",
    "tunnelActions.shareTunnel": "分享通道",
    "tunnelActions.manageSharing": "管理分享",
    "tunnelActions.leaveTunnel": "離開通道",
    "tunnelActions.more": "更多",
    "tunnelActions.portForwarding": "埠轉發",
    "tunnelActions.portForwardingHint": "轉發埠、SOCKS 代理、複製檔案，附流程圖",
    "tunnelActions.sshConfig": "SSH 設定",
    "tunnelActions.sshConfigHint": "放進你的 ~/.ssh/config 的 Host 區塊",
    "tunnelActions.network": "區網主機",
    "tunnelActions.networkHint": "這台裝置背後的機器：掃描與連線",
    "tunnelActions.desktopHint": "在瀏覽器裡看、操作它的畫面（RDP / VNC）",
    "tunnelActions.installScript": "裝置安裝腳本",
    "tunnelActions.targetServerUsersHint": "可以在裝置上登入的 OS 帳號",
    "tunnelActions.shareHint": "讓其他 Telepy 使用者存取",
    "tunnelActions.logsHint": "登入、斷線、被拒絕的連線，以及誰改了什麼",
    "tunnelActions.leaveHint": "把這條分享的通道從你的清單移除",
    "tunnelActions.deleteTunnel": "刪除通道",
    "tunnelActions.deleteHint": "為所有人移除這條通道與金鑰",
    "tunnelActions.terminalHint": "在裝置上開啟網頁終端機",
    "tunnelActions.filesHint": "瀏覽、上傳與下載檔案（SFTP）",
    "tunnelActions.browserHint": "從裝置的網路瀏覽網頁",
    "tunnelActions.offlineHint": "裝置目前離線",
    "tunnelActions.deviceKeys": "裝置金鑰",
    "tunnelActions.deviceKeysHint": "把你的 SSH 金鑰裝到這台裝置",

    "tunnelActions.moveToGroup": "移到群組",
    "tunnelActions.moveToGroupHint": "你自己的列表資料夾",

    "tunnelActions.groupQuick": "快速前往",
    "tunnelActions.groupPage": "通道頁面",
};
