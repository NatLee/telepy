/**
 * 刪除隧道的六步（後端 `api/tunnels.rs` `DeleteSteps` 同一份順序）與純函式：事先的計畫（哪幾步會做、為什麼略過）、
 * 每一步做完的那一行結果、整件事的結論，以及圖上「裝置上的服務 / 金鑰」「Telepy」「連線」現在的樣子。
 * service = 找出並刪掉裝置上跑隧道的東西、keys = authorized_keys（這兩步同時做）；stop = 停止服務、等裝置自己斷線；
 * telepy = 從 Telepy 刪掉（帳號、分享、AI session、錄影、授權）；disconnect = 斷開裝置；watch = 刪掉之後，看它還會不會來。
 * The six steps of a tunnel delete (same order as the backend's `DeleteSteps`) and pure helpers: the plan (which steps
 * run, why the others are skipped), each step's one-line result, the verdict, and what the diagram's device service /
 * keys, Telepy and link look like now. The service and the keys are cleaned side by side; watching whether the device
 * tries again comes last, when the tunnel is already gone.
 */
import { stepViews, worstEnding, type PlannedStep, type RunPhase, type StepEvent, type StepState, type StepView } from "./progressSteps.ts";
import type { TranslationKey } from "@/locales/en";

export const DELETE_STEPS = ["service", "keys", "stop", "telepy", "disconnect", "watch"] as const;
export type DeleteStepId = (typeof DELETE_STEPS)[number];

/** `TUNNEL-DELETE-PROGRESS` / 回應的 `steps` 裡的一步。/ One step of the progress notification / the report's `steps`. */
export interface DeleteStepEvent extends StepEvent<DeleteStepId> {
    /** `forced` = 刪除時選了「跳過裝置」。/ `forced` = "skip the device" was chosen during the delete. */
    reason?: "off" | "offline" | "forced" | "look_failed" | "not_stopped" | "not_found" | "still_connected" | "came_back" | string;
    found?: number;
    errors?: number;
    removed?: number;
    failed?: number;
    service_key?: boolean;
    keys_left?: number;
    ai_sessions?: number;
    revoked?: number;
    detached?: number;
    was_connected?: boolean;
}

export type DeleteStepView = StepView<DeleteStepId> & { event?: DeleteStepEvent };

/**
 * 刪除請求的選項：使用者選什麼就送什麼，不拿開視窗時那一次檢查的「在不在線上」來改——那是當時的狀態，裝置可能在按下刪除
 * 前連回來。在不在線上由伺服器在刪的那一刻判斷（離線就自己跳過裝置的步驟），`telepy rm` 也是這樣送。
 * The delete request's options: what the person chose is what is sent, never changed by the "online" of the check made
 * when the dialog opened, which is that moment's state: the device may come back before Delete is pressed. The server
 * judges it at the moment of the delete (offline = it skips the device's steps itself), as it does for `telepy rm`.
 * `anyway`：看裝置時斷了也照刪；沒說就停下來問人（409 `device_not_seen`）。/ `anyway`: delete even when the look at the
 * device breaks off; otherwise the server stops there and the person is asked (409 `device_not_seen`).
 */
export function deleteQuery(options: { removeDeviceKeys: boolean; removeService: boolean }, revokeGrantIds: readonly number[], anyway = false): URLSearchParams {
    return new URLSearchParams({
        remove_device_keys: String(options.removeDeviceKeys),
        remove_service: String(options.removeService),
        revoke_grants: "false",
        revoke_grant_ids: revokeGrantIds.join(","),
        stop_when_unseen: String(!anyway),
    });
}

/** 沒看完的一個帳號與斷在哪。/ An account whose look broke off, and where. */
export interface UnseenAccount {
    account: string;
    error: string | null;
}

/**
 * 伺服器停下來沒有刪，因為看裝置時斷了：哪些帳號；別的回應 = null。
 * The server stopped without deleting because its look at the device broke off: which accounts; null for any other answer.
 */
export function unseenDevice(status: number, body: unknown): UnseenAccount[] | null {
    const b = body as { code?: unknown; accounts?: unknown } | null;
    if (status !== 409 || b?.code !== "device_not_seen") return null;
    return Array.isArray(b.accounts) ? (b.accounts as UnseenAccount[]) : [];
}

/**
 * 這則通知是不是說這條通道在裝置那邊變了：連上或斷線（`UPDATE-TUNNEL-STATUS`，帶 `tunnels: [{id}]`；或一份完整的在線清單
 * `UPDATE-TUNNEL-STATUS-DATA`，跟畫面上的檢查 `shown` 不一樣才算；還沒有檢查就比不出來，也算），或在裝置上被移除
 * （`TUNNEL-LEFT`，帶 `tunnel_id`）。開著的刪除視窗收到就重新檢查一次。
 * Whether a notification says this tunnel changed on its device's side: connected or dropped (`UPDATE-TUNNEL-STATUS`,
 * with `tunnels: [{id}]`; or `UPDATE-TUNNEL-STATUS-DATA`, the whole list of who is online, when it differs from the check
 * on screen, `shown`, or there is none yet to tell by), or removed on its device (`TUNNEL-LEFT`, with `tunnel_id`). An
 * open delete dialog then checks again.
 */
export function deviceStateChanged(action: string, msg: Record<string, unknown>, tunnelId: number, shown?: { online: boolean; tunnel: { reverse_port: number } } | null): boolean {
    if (action === "TUNNEL-LEFT") return msg.tunnel_id === tunnelId;
    if (action === "UPDATE-TUNNEL-STATUS-DATA") return Array.isArray(msg.data) && (!shown || msg.data.map(String).includes(String(shown.tunnel.reverse_port)) !== shown.online);
    if (action !== "UPDATE-TUNNEL-STATUS") return false;
    return Array.isArray(msg.tunnels) && msg.tunnels.some((t) => typeof t === "object" && t !== null && (t as { id?: unknown }).id === tunnelId);
}

/** 兩次檢查之間，圖和計畫會不一樣的那兩件事變了沒有。/ Whether what the diagram and the plan depend on differs between two checks. */
export function planDiffers(before: { online: boolean; left_at?: string | null }, after: { online: boolean; left_at?: string | null }): boolean {
    return before.online !== after.online || (before.left_at ?? null) !== (after.left_at ?? null);
}

/**
 * 事先的計畫：裝置的三步（找服務、停、看）只有在線又選了移除服務才做；金鑰那步要在線；Telepy 與斷線一定做。
 * The plan: the three service steps need the device online and the option on; keys need it online; the rest always run.
 */
export function deletePlan(online: boolean, removeService: boolean): PlannedStep<DeleteStepId>[] {
    const service = online && removeService;
    const serviceReason = !online ? "offline" : "off";
    return [
        { id: "service", run: service, reason: service ? undefined : serviceReason },
        { id: "keys", run: online, reason: online ? undefined : "offline" },
        { id: "stop", run: service, reason: service ? undefined : serviceReason },
        { id: "telepy", run: true },
        { id: "disconnect", run: true },
        { id: "watch", run: service, reason: service ? undefined : serviceReason },
    ];
}

export function deleteSteps(online: boolean, removeService: boolean, events: readonly DeleteStepEvent[], phase: RunPhase): DeleteStepView[] {
    const views = stepViews(DELETE_STEPS, deletePlan(online, removeService), events, phase) as DeleteStepView[];
    // 人把「移除服務」關掉之後裝置才離線：伺服器回報「選項關閉」。對人來說原因是離線，做完之後也一樣，不能變成
    // 「服務會在裝置上一直重試」。（選項開著時伺服器自己就回報離線。）/ The person turned "remove the service" off and
    // the device went offline afterwards: the server reports "the option is off". To a person the reason is that it
    // is offline, after the delete as before it, and not "the service keeps retrying on the device". (With the option
    // on, the server reports offline itself.)
    if (!online) {
        for (const v of views) {
            if (v.state === "skipped" && v.reason === "off") v.reason = "offline";
        }
    }
    return views;
}

/** 翻譯鍵 + 變數。/ A translation key with its variables. */
export interface Text {
    key: TranslationKey;
    vars?: Record<string, string | number>;
}

/**
 * 一步的那一行：還沒做 = 會怎麼做（`plan`），略過 = 為什麼，做完 = 結果。
 * The step's line: before it runs what it will do, when skipped why, when finished the result.
 */
export function stepLine(view: DeleteStepView, ctx: { keys: number; lanHosts: number; left?: boolean }): Text {
    const e = view.event;
    const s = view.state;
    if (s === "skipped") {
        // 裝置自己說過服務已經移除：不是「連不到」，是那邊沒有東西可收。/ The device itself said the service was removed:
        // not "can't reach it", there is nothing to take off it.
        if (view.id === "service" && view.reason === "offline" && ctx.left) return { key: "deleteTunnel.line.serviceLeft" };
        const why = view.reason === "offline" ? "Offline" : view.reason === "not_stopped" ? "NotStopped" : view.reason === "forced" ? "Forced" : "Off";
        if (view.id === "keys") {
            const count = e?.keys_left ?? ctx.keys;
            // 離線、Telepy 也沒替人裝過金鑰：留在那邊的只有它自己的登入金鑰，不寫「0 把」。/ Offline with no key Telepy
            // installed for people: only its own login key stays there, and "0 keys" is not written.
            // （裝置自己移除過的：那把金鑰當時可能已經一起拿掉了，所以說「如果留著」。）/ (Removed on the device
            // itself: that key may have gone with the uninstall, so it is "if it was kept".)
            if (view.reason !== "forced" && count === 0) return { key: ctx.left ? "deleteTunnel.line.keysLeftNone" : "deleteTunnel.line.keysOfflineNone" };
            return { key: view.reason === "forced" ? "deleteTunnel.line.keysForced" : "deleteTunnel.line.keysOffline", vars: { count } };
        }
        return { key: `deleteTunnel.line.${view.id}${why}` as TranslationKey };
    }
    if (s === "waiting" || s === "active" || !e || (s === "failed" && e.state !== "failed")) {
        // 還沒有結果（或請求失敗、這步沒回報）：說會怎麼做。/ No result yet: what it will do.
        if (view.id === "telepy") return { key: ctx.lanHosts > 0 ? "deleteTunnel.plan.telepyLan" : "deleteTunnel.plan.telepy", vars: { count: ctx.lanHosts } };
        return { key: `deleteTunnel.plan.${view.id}` as TranslationKey };
    }
    switch (view.id) {
        case "service":
            // 看到一半斷了：沒找到不等於沒有。/ The look broke off: not found is not absent.
            if (e.reason === "look_failed") return { key: "deleteTunnel.line.serviceUnseen" };
            if (s === "failed") return { key: "deleteTunnel.line.serviceFailed" };
            if ((e.found ?? 0) === 0) return { key: "deleteTunnel.line.serviceNone" };
            return { key: (e.errors ?? 0) > 0 ? "deleteTunnel.line.serviceSome" : "deleteTunnel.line.serviceFound", vars: { count: e.found ?? 0, errors: e.errors ?? 0 } };
        case "keys":
            if (s === "done") return { key: e.service_key ? "deleteTunnel.line.keysDoneShared" : "deleteTunnel.line.keysDone", vars: { count: e.removed ?? 0 } };
            return { key: "deleteTunnel.line.keysFailed", vars: { failed: e.failed ?? 0, count: e.keys_left ?? 0 } };
        case "stop":
            if (s === "done") return { key: "deleteTunnel.line.stopDone" };
            return { key: e.reason === "not_found" ? "deleteTunnel.line.stopNothing" : "deleteTunnel.line.stopStill" };
        case "watch":
            return { key: s === "failed" ? "deleteTunnel.line.watchCameBack" : "deleteTunnel.line.watchDone" };
        case "telepy": {
            const parts = [e.ai_sessions ? "s" : "", e.revoked ? "r" : "", e.detached ? "d" : ""].filter(Boolean).length;
            return { key: parts > 0 ? "deleteTunnel.line.telepyMore" : "deleteTunnel.line.telepyDone", vars: { sessions: e.ai_sessions ?? 0, revoked: e.revoked ?? 0, detached: e.detached ?? 0 } };
        }
        case "disconnect":
            return { key: e.was_connected ? "deleteTunnel.line.disconnectDone" : "deleteTunnel.line.disconnectGone" };
    }
}

/**
 * 做完之後的一句結論：失敗 / 要注意的那步說了算，全部順利時看服務有沒有一起拿掉。裝置離線時，看它是不是自己說過
 * 服務已經移除（`device.left`），以及 Telepy 替人裝的金鑰還有幾把留在那邊（`device.keys`）。
 * The verdict once finished: a failed / warning step decides; when everything went fine, whether the service went too.
 * For an offline device, whether it had said itself that the service was removed (`device.left`) and how many keys
 * Telepy installed for people are still there (`device.keys`).
 */
export function deleteVerdict(views: readonly DeleteStepView[], device: { left: boolean; keys: number } = { left: false, keys: 0 }): { tone: "tip" | "warning" | "danger"; key: TranslationKey; vars?: Record<string, number> } {
    const worst = worstEnding(views);
    const by = (id: DeleteStepId) => views.find((v) => v.id === id);
    // 跳過了裝置：Telepy 這邊刪乾淨了，裝置上的東西沒人看過。/ The device was skipped: nobody looked at what is left there.
    if (views.some((v) => v.reason === "forced")) return { tone: "warning", key: "deleteTunnel.verdict.forced" };
    if (worst === "failed" || worst === "warn") {
        const watch = by("watch");
        if (watch?.state === "failed") return { tone: "danger", key: "deleteTunnel.verdict.cameBack" };
        if (by("service")?.event?.reason === "look_failed") return { tone: "warning", key: "deleteTunnel.verdict.unseen" };
        if (by("keys")?.state === "failed" || by("keys")?.state === "warn") return { tone: "warning", key: "deleteTunnel.verdict.keysLeft" };
        return { tone: "warning", key: "deleteTunnel.verdict.serviceLeft" };
    }
    if (by("service")?.state === "done") return { tone: "tip", key: "deleteTunnel.verdict.clean" };
    if (by("keys")?.reason === "offline") {
        if (!device.left) return { tone: "warning", key: "deleteTunnel.verdict.offline" };
        // 裝置說過服務已經在那邊移除：不必再叫人去跑移除腳本。但裝置上的移除不碰 Telepy 替人裝的金鑰，還有的話照樣要提醒。
        // The device said the service was already removed there, so nobody is sent to run the uninstall script. An
        // uninstall there never touches the keys Telepy installed for people, so those still call for a warning.
        return device.keys > 0 ? { tone: "warning", key: "deleteTunnel.verdict.leftKeys", vars: { count: device.keys } } : { tone: "tip", key: "deleteTunnel.verdict.left" };
    }
    return { tone: "warning", key: "deleteTunnel.verdict.serviceKept" };
}

/**
 * 還沒看完裝置會不會又來時已經確定的結論：要注意的事（金鑰沒清完、服務可能還在、跳過了裝置）不會因為再等幾秒而變好，先說；
 * 「全部清乾淨」要等看完才說得準（沒有 = null）。「沒看完」= 那一步開始了，它自己的結束還沒來：還在看，或看到一半請求斷了
 * （那時步驟會被標成失敗，但沒有人看到裝置又來，不能說它來了）。看完之後就是 `deleteVerdict`。
 * The verdict that is certain while the watch for the device coming back has not ended: what calls for attention (keys
 * left, a service that may still be there, a skipped device) does not get better by waiting those seconds, so it is
 * said at once; "all cleaned up" is only true once the watch is over (null until then). "Not ended" = the step began
 * and its own end has not come: still watching, or the request was lost during it (the step is then marked failed, but
 * nobody saw the device come back, so nothing may say it did). Afterwards it is `deleteVerdict`.
 */
export function verdictSoFar(views: readonly DeleteStepView[], device: { left: boolean; keys: number } = { left: false, keys: 0 }): ReturnType<typeof deleteVerdict> | null {
    if (!views.some((v) => v.id === "watch" && v.event?.state === "active")) return deleteVerdict(views, device);
    const verdict = deleteVerdict(views.map((v) => (v.id === "watch" ? { ...v, state: "active" } : v)), device);
    return verdict.tone === "tip" ? null : verdict;
}

/**
 * 「開始看裝置會不會又來」那則進度帶著的報告：到那一刻為止的整份報告，只差它有沒有又來。人可以在看的時候先走，而要自己動手的事
 * （要 root 的指令、沒清成的帳號）只寫在報告裡。別的進度、舊的後端 = null。
 * The report that the "now watching whether the device comes back" progress carries: the whole report up to that
 * moment, all but whether it comes back. A person may leave during the watch, and what is left to do by hand (commands
 * that need root, accounts that failed) is only in the report. Null for any other progress and from an older backend.
 */
export function reportBeforeWatch<R extends object>(msg: Record<string, unknown>): R | null {
    return msg.step === "watch" && msg.state === "active" && typeof msg.report === "object" && msg.report !== null ? (msg.report as R) : null;
}

/** 正在等裝置的那步（可以叫它跳過裝置）。`watch` 不算：那時通道已經刪掉了，沒有東西可跳過。/ A device step is running now
 *  (the delete can be told to skip the device). Not `watch`: the tunnel is gone by then and nothing is left to skip. */
export function waitingOnDevice(views: readonly DeleteStepView[]): boolean {
    return views.some((v) => v.state === "active" && (v.id === "service" || v.id === "keys" || v.id === "stop"));
}

/** 通道已經刪掉，只剩看裝置會不會又來：不想等的人可以走了。/ The tunnel is gone and all that is left is watching whether
 *  the device tries again: whoever does not want to wait may leave. */
export function onlyWatching(views: readonly DeleteStepView[]): boolean {
    return views.some((v) => v.id === "disconnect" && v.state === "done") && views.some((v) => v.id === "watch" && v.state === "active");
}

/** 圖上的四樣東西。/ The diagram's four parts. */
export interface DeleteFlowStates {
    /** 裝置上跑隧道的服務。/ The tunnel service on the device. */
    service: StepState;
    /** authorized_keys。 */
    keys: StepState;
    telepy: StepState;
    /** Telepy ─ 裝置那條連線。/ The link between Telepy and the device. */
    link: StepState;
}

/**
 * 圖上每一樣東西的狀態。服務合併找 / 停 / 看三步：全略過 = 略過，有失敗 = 失敗，有進行中、或做完一部分還有沒做的 = 進行中，
 * 有要注意 = 要注意，還沒開始 = 待命，其餘做完。
 * Each diagram part's state. The service merges its three steps: all skipped = skipped, any failed = failed, any active
 * (or partly done with more to come) = active, any warn = warn, none started = waiting, else done.
 */
export function flowStates(views: readonly DeleteStepView[]): DeleteFlowStates {
    const by = (id: DeleteStepId): StepState => views.find((v) => v.id === id)?.state ?? "waiting";
    const ss = (["service", "stop", "watch"] as const).map(by).filter((s) => s !== "skipped");
    const service: StepState =
        ss.length === 0
            ? "skipped"
            : ss.includes("failed")
              ? "failed"
              : ss.includes("active") || (ss.includes("waiting") && ss.some((s) => s !== "waiting"))
                ? "active"
                : ss.includes("waiting")
                  ? "waiting"
                  : ss.includes("warn")
                    ? "warn"
                    : "done";
    return { service, keys: by("keys"), telepy: by("telepy"), link: by("disconnect") };
}
