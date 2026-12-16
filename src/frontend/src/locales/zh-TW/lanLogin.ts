import type { lanLogin as source } from "../en/lanLogin.ts";

export const lanLogin: Record<keyof typeof source, string> = {
    "lanLogin.title": "存一組 {host} 的登入",
    "lanLogin.description": "密碼、私鑰，或兩者都填。Telepy 在跳到這台機器時交給 SSH，不會出現在終端機裡。",
    "lanLogin.label": "名稱",
    "lanLogin.login": "登入帳號",
    "lanLogin.password": "密碼",
    "lanLogin.passwordHint": "經 askpass 交給 SSH，不經過終端機。",
    "lanLogin.key": "私鑰",
    "lanLogin.keyHint": "貼上整個檔案（OpenSSH 或 PEM 格式）。有密語的金鑰會被拒絕，SSH 解不開。",
    "lanLogin.needOne": "請填密碼、私鑰，或兩者。",
    "lanLogin.save": "儲存",
    "lanLogin.saved": "已存 {label}。",
    "lanLogin.note": "伺服器端加密儲存，只有你能用、只對這台機器有效。可在偏好設定 → 已存的登入管理。",
};
