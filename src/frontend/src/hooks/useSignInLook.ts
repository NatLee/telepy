/**
 * 登入頁要畫成哪個樣子：每次載入頁面向公開的 `/api/auth/sign-in-page` 問一次，答案記在 localStorage
 * （`telepy.signinLook`），下次一打開就是對的樣子、不用等。知道之前回 null，頁面只畫空的外框——
 * 所以靜態 HTML 與第一個畫面在兩種樣子下都一樣，不會先閃過產品介紹。
 * Which look the sign-in pages use: asked once per page load from the public endpoint and remembered in localStorage
 * (`telepy.signinLook`) so the next visit paints the right look at once. Null until known; the pages then paint an
 * empty frame, so the static HTML and the first frame are the same for both looks and never flash the product copy.
 */
import { useSyncExternalStore } from "react";
import { DEFAULT_LOOK, effectiveGoogleClientId, parseSignInLook, type SignInLook } from "@/lib/signinLook";
import type { RegistrationMode } from "@/lib/registration";
import type { SsoButton } from "@/lib/sso";
import { freshness } from "@/lib/freshness";

const STORAGE_KEY = "telepy.signinLook";
const listeners = new Set<() => void>();
/** undefined = 還沒讀快取。/ undefined = the cache has not been read yet. */
let current: SignInLook | null | undefined;
let asked = false;
/**
 * 這次載入頁面後伺服器已經回答過了（不是只有快取）。註冊頁要等它：快取裡的註冊狀態可能是舊的。
 * The server answered since this page load (not just the cache). The sign-up page waits for it: a cached
 * registration mode may be stale.
 */
let answered = false;
/** 伺服器最後一次回答的時間（毫秒）。/ When the server last answered, in ms. */
let answeredAt = 0;
/**
 * 每次問都取號，只放最新的回答：連按兩次開關會問兩次，舊的回答晚到曾把剛關掉的提供者按鈕放回快取。
 * Each ask takes a number and only the newest answer is published: two quick toggles ask twice, and the older answer
 * arriving late once put a provider just switched off back into the cache.
 */
const answers = freshness();

function readCache(): SignInLook | null {
    try {
        const raw = localStorage.getItem(STORAGE_KEY);
        return raw ? parseSignInLook(JSON.parse(raw)) : null;
    } catch {
        return null;
    }
}

function publish(next: SignInLook, fromServer = false) {
    const firstAnswer = fromServer && !answered;
    if (fromServer) {
        answered = true;
        answeredAt = Date.now();
    }
    const same =
        current &&
        current.style === next.style &&
        current.oauthStyle === next.oauthStyle &&
        current.cliStyle === next.cliStyle &&
        current.consentStyle === next.consentStyle &&
        current.message === next.message &&
        current.googleClientId === next.googleClientId &&
        current.registration === next.registration &&
        JSON.stringify(current.sso) === JSON.stringify(next.sso);
    current = next;
    try {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch {
        // 寫不進去就只記在這次。/ Storage blocked: keep it for this page only.
    }
    if (!same || firstAnswer) listeners.forEach((l) => l());
}

/**
 * 問後端。舊後端沒有這支（404）或回了看不懂的東西 = 一般樣子；連不上時有快取就用快取，沒有才用一般樣子。
 * Ask the backend. An older backend (404) or an odd answer = standard; when unreachable, the cache wins if any.
 */
async function ask() {
    const base = process.env.NEXT_PUBLIC_API_BASE || "";
    const n = answers.take();
    try {
        const res = await fetch(`${base}/api/auth/sign-in-page`, { cache: "no-store" });
        const look = res.ok ? parseSignInLook(await res.json().catch(() => null)) : null;
        // 之後問的已經先回答了：這個舊的不放。/ A later ask already answered: this older one is dropped.
        if (!answers.accept(n)) return;
        publish(look ?? DEFAULT_LOOK, true);
    } catch {
        // 失敗的這次也佔住它的位置：比它早問的答案晚到，也不能把更舊的樣子放回去。/ A failed ask still takes its place:
        // an answer to an earlier ask, arriving later, must not put an older look back.
        if (!answers.accept(n)) return;
        publish(current ?? DEFAULT_LOOK, true);
    }
}

/** 再問一次（註冊頁的「再試一次」）。/ Ask again (the sign-up page's "Try again"). */
export function refreshSignInLook() {
    answered = false;
    listeners.forEach((l) => l());
    void ask();
}

/**
 * 這次的回答比 `ms` 舊就再問一次。註冊頁掛上來時用：從登入頁點「建立帳號」過來不會重新載入，而整個分頁只在載入時
 * 問過一次（根 layout 一直訂閱著），那個回答可能是管理員關掉註冊之前的。
 * Ask again when this load's answer is older than `ms`. For the sign-up page's mount: "Create an account" on the
 * sign-in page doesn't reload the document, and the tab asks only once per load (the root layout stays subscribed),
 * so that answer may be from before an administrator closed registration.
 */
export function refreshSignInLookIfOlder(ms: number) {
    if (answered && Date.now() - answeredAt > ms) refreshSignInLook();
}

/** 每次有登入頁掛上來就重問一次（管理員剛改過、登出後回到登入頁）。/ Re-asked whenever a sign-in page mounts again. */
function subscribe(listener: () => void) {
    listeners.add(listener);
    if (!asked) {
        asked = true;
        void ask();
    }
    return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
            asked = false;
            answered = false;
        }
    };
}

/** 網站設定存好後更新這個瀏覽器的快取（登出時馬上是新的樣子）。/ Refresh this browser's cache after a save. */
export function rememberSignInLook(look: SignInLook) {
    // 網站設定頁組出來的樣子沒有 Google client ID：沿用已知的。/ The settings page's look has no client ID: keep the known one.
    publish({
        ...look,
        googleClientId: look.googleClientId ?? current?.googleClientId ?? null,
        sso: look.sso ?? current?.sso ?? null,
        registration: look.registration ?? current?.registration ?? null,
    });
}

/** 管理員改了註冊的狀態：這個瀏覽器的登入頁跟著換（「建立帳號」連結）。/ After an admin's change, refresh this browser's sign-up link. */
export function rememberRegistration(registration: RegistrationMode) {
    // 沒有快取就不寫：寫一個預設樣子進去，下次登入頁會先閃一下一般樣子。/ No cache: don't plant a default look.
    const base = current ?? readCache();
    if (!base || base.registration === registration) return;
    publish({ ...base, registration });
}

function snapshot(): SignInLook | null {
    if (current === undefined) current = readCache();
    return current;
}

export function useSignInLook(): SignInLook | null {
    return useSyncExternalStore(subscribe, snapshot, () => null);
}

/**
 * 伺服器這次回答過之後的樣子（之前 = null）。註冊頁用它決定給不給表單；外框可以先照 `useSignInLook` 的快取畫。
 * The look once the server answered this time (null before). The sign-up page decides on its form with it; the frame
 * may paint from `useSignInLook`'s cache first.
 */
export function useAnsweredSignInLook(): SignInLook | null {
    return useSyncExternalStore(subscribe, () => (answered ? snapshot() : null), () => null);
}

/** 登入頁的「建立帳號」：註冊要核准或開放時才有。/ Whether the sign-in page offers "Create an account". */
export function useRegistrationMode(): RegistrationMode | null {
    return useSignInLook()?.registration ?? null;
}

/**
 * 登入按鈕的 Google client ID（從同一支公開端點、同一份快取）；還不知道 = undefined。
 * The Google client ID for the sign-in buttons, from the same endpoint and cache; undefined until known.
 */
export function useGoogleClientId(): string | undefined {
    return effectiveGoogleClientId(useSignInLook(), process.env.NEXT_PUBLIC_GOOGLE_CLIENT_ID);
}

const NO_BUTTONS: SsoButton[] = [];

/** 登入頁的單一登入按鈕（同一支公開端點、同一份快取）；不知道 = 沒有。/ The sign-in page's SSO buttons; unknown = none. */
export function useSsoButtons(): SsoButton[] {
    return useSignInLook()?.sso ?? NO_BUTTONS;
}

/** 管理員改了身分提供者：這個瀏覽器的登入頁按鈕跟著換。/ After an admin's change, refresh this browser's SSO buttons. */
export function rememberSsoButtons(sso: SsoButton[]) {
    const base = current ?? readCache() ?? DEFAULT_LOOK;
    if (JSON.stringify(base.sso) === JSON.stringify(sso)) return;
    publish({ ...base, sso });
}
