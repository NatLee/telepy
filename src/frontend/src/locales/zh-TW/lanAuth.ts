import type { lanAuth as source } from "../en/lanAuth.ts";

export const lanAuth: Record<keyof typeof source, string> = {
    "lanAuth.label": "登入方式",
    "lanAuth.telepy": "Telepy 的金鑰",
    "lanAuth.prompt": "在終端機裡輸入密碼",
    "lanAuth.savedOption": "已存：{name}",
    "lanAuth.save": "存一組這台機器的登入",
    "lanAuth.hint.telepy": "那台機器的 authorized_keys 裡有 Telepy 的金鑰就能直接登入（終端機的「服務金鑰」按鈕看得到）；沒有就在終端機裡問密碼。",
    "lanAuth.hint.telepyNotAllowed": "你不能用 Telepy 的金鑰登入 {login}：在這台裝置上它只能登入允許給你的帳號（{accounts}）。改用其中一個，或改成輸入密碼。",
    "lanAuth.hint.prompt": "不出示任何金鑰，直接在終端機裡輸入那台機器的密碼。",
    "lanAuth.hint.saved": "憑證庫裡的密碼和 / 或私鑰：伺服器端加密，只有你能用、只對這台機器有效。",
};
