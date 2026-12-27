/**
 * 一個帳號現在能用哪些方式登入（profile 與管理員密碼狀態的 `ways_in`），以及拿掉某個方式之後還進不進得來。
 * 跟後端 `crate::ways_in` 同一條規則：passkey 算（免帳號登入），驗證器 App 與復原碼不算；Google 只在伺服器有 Google
 * 登入時算，單一登入只算開著的提供者（後端已經濾掉關著的）。
 * Which ways an account can sign in with now (`ways_in` on the profile and the admin password state), and whether
 * removing one still leaves a way in. Same rule as the backend's `crate::ways_in`: a passkey counts, an authenticator
 * app or recovery codes don't; Google only while the server has it; SSO only for providers switched on (the backend
 * leaves out the ones that are off).
 */
export interface WaysIn {
    password: boolean;
    passkeys: number;
    google: boolean;
    sso: { id: number; name: string }[];
}

/** passkey 以外還有沒有路。/ Whether anything besides passkeys gets them in. */
function beyondPasskeys(w: WaysIn): boolean {
    return w.password || w.google || w.sso.length > 0;
}

/** 刪一把 passkey 之後還進得來嗎（沒有資料 = 舊後端，讓後端決定；一把都沒有 = 沒有「最後一把」）。/ Still a way in after one passkey goes (with none there is no last one to keep). */
export function canRemovePasskey(w: WaysIn | null | undefined): boolean {
    return !w || w.passkeys !== 1 || beyondPasskeys(w);
}

/** 管理員重設兩步驟（所有 passkey 一起清掉）之後還進得來嗎。/ Still a way in after an admin's two-step reset. */
export function canResetTwoStep(w: WaysIn | null | undefined): boolean {
    return !w || w.passkeys === 0 || beyondPasskeys(w);
}
