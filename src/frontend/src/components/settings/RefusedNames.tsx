"use client";

/**
 * 網站設定 → 裝置與網路 →「不給通道用的名稱」：名單是可以移除的標籤，貼上一串會自動拆開（有一筆不行就整批不加，把不行的
 * 列出來），空名單說明代表什麼、可以放回一開始的名單，還有「試一個名稱」（規則擋的、名單擋的、都不擋的分開說）。
 * 每次加入或移除就存；一次只存一個（存的時候不能再動，不然較早的失敗會把較新的改動蓋回去），存完用伺服器整理過的值。
 * 規則本身在 `lib/tunnelNamesRefused.ts`（有測試、與後端同一份）。
 *
 * **存的是增減，不是整份名單**（`{add, remove}`，後端照它自己現在的名單套用）：面板手上的名單可能是舊的（設定沒載到、
 * 上一次存的結果沒收到、整頁重新掛上時載到的是存之前的），送整份就會把沒看到的那幾筆蓋掉。送增減的話，舊名單最多讓畫面
 * 暫時不對，不會掉資料；要加的也照打的送，不先跟畫面上的名單比（畫面上有的伺服器不一定有）。另外三件事讓畫面盡快對：
 * 設定沒載到（`values` 裡沒有這個字串）時只說載不到、給「重新載入」；存的結果不清楚（沒回應、5xx、回應裡沒有名單）就
 * 重新載入，不說成功；發出那次存的面板存完時如果已經被卸載（換了分頁、整頁重新掛上），結果就沒人收，這件事記在元件外的
 * `saves.unseen`，**現在或之後掛上的**面板看到就重新載入（不把那次回應的值塞給新的一頁：那些值可能比新的一頁剛載到的
 * 還舊）。還在存的時候不能動。
 *
 * Site settings → Devices & network → "Names no tunnel is given": the list as removable chips, a pasted list is split
 * (one bad entry and nothing of the batch is added, with the bad ones named), the empty state says what empty means
 * and can put the starting list back, and "Try a name" tells a rule's refusal, the list's and neither apart. Every
 * add / remove saves; one save at a time (nothing can be changed while one is on its way, or an earlier failure would
 * roll a newer change back), and the server's tidied value is what is shown afterwards. The logic is in
 * `lib/tunnelNamesRefused.ts` (tested, the same as the backend's).
 *
 * **A save is a change, not the whole list** (`{add, remove}`, which the backend applies to the list it holds now):
 * the panel's copy may be old (the settings did not load, the answer to the last save never arrived, a page mounted
 * again loaded what was there before the save), and a whole list would overwrite the entries it never saw. With a
 * change an old copy can make the screen wrong for a moment and loses nothing; what is typed is sent as typed and not
 * compared with the list on the screen first (the server may not have what the screen shows). Three more things make
 * the screen right soon: when the settings did not load (`values` holds no string for the key) the panel says so and
 * offers "Load again"; when a save's outcome is unclear (no answer, a 5xx, an answer without the list) the settings
 * are loaded again and no success is claimed; and when the panel that started a save is gone by the time it is over
 * (the tab was left, the page mounted again) nobody has taken the result, which `saves.unseen` remembers outside the
 * component, and a panel mounted **now or later** loads the settings again on seeing it (the answer's values are not
 * pushed into the new page: they may be older than what that page has just loaded). Nothing can be changed while a
 * save is on its way.
 */
import React, { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Ban, Plus, RefreshCw, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Chip, SectionHeading } from "@/components/ui/section";
import { useToast } from "@/components/ui/Toast";
import { useTunnelNameError } from "@/components/tunnels/TunnelNameHelp";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { addEntries, checkName, draftText, parseStored, storedLength, REFUSED_DEFAULT, REFUSED_MAX, type AddResult, type EntryProblem } from "@/lib/tunnelNamesRefused";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";

/** 由這個面板編輯，一般的設定清單不列。/ Edited here, so the generic list leaves it out. */
export const REFUSED_NAME_KEYS = ["tunnel_names_refused"];

const KEY = "tunnel_names_refused";

const WHY: Record<EntryProblem, TranslationKey> = {
    chars: "refusedNames.why.chars",
    everything: "refusedNames.why.everything",
    tooLong: "refusedNames.why.tooLong",
};

/** 名單的增減（後端照它現在的名單套用）。/ A change to the list (the backend applies it to the list it holds now). */
interface Change {
    add?: string[];
    remove?: string[];
}

/**
 * 存的狀態，放在元件外：存的途中換分頁或整頁重新掛上，面板會被卸載、回來是新的一個。它要知道還有一次存沒完（`count`），
 * 也要知道有沒有一次存完了卻沒人收到結果（`unseen`：發出它的面板那時已經不在）。
 * The state of saving, kept outside the component: leaving the tab or mounting the page again during a save unmounts
 * the panel, and a new one comes back. It has to know a save is not over (`count`), and whether a save ended with
 * nobody there to take its result (`unseen`: the panel that started it was gone by then).
 */
const saves = {
    count: 0,
    unseen: false,
    listeners: new Set<() => void>(),
    subscribe(listener: () => void) {
        saves.listeners.add(listener);
        return () => { saves.listeners.delete(listener); };
    },
    set(count: number, unseen: boolean) {
        saves.count = count;
        saves.unseen = unseen;
        saves.listeners.forEach((listener) => listener());
    },
};

export function RefusedNamesPanel({ values, onSaved, reload }: {
    values: Record<string, unknown>;
    onSaved: (values: unknown) => void;
    /** 重新載入設定（沒載到時，與存的結果不清楚時）。/ Load the settings again (when they did not load, and when a save's outcome is unclear). */
    reload: () => void;
}) {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    const ruleText = useTunnelNameError();
    const stored = values[KEY];
    const loaded = typeof stored === "string";
    const saved = parseStored(loaded ? stored : "");
    /** 這個面板正在存、先畫上去的名單（存完就不用了）。/ The list this panel shows at once while it saves (dropped when the save is over). */
    const [saving, setSaving] = useState<string[] | null>(null);
    const busy = useSyncExternalStore(saves.subscribe, () => saves.count > 0, () => false);
    const unseen = useSyncExternalStore(saves.subscribe, () => saves.unseen && saves.count === 0, () => false);
    const list = saving ?? saved;
    const [draft, setDraft] = useState("");
    const [notice, setNotice] = useState<Pick<AddResult, "rejected" | "duplicates" | "full"> | null>(null);
    const [name, setName] = useState("");
    // 存完時這個面板還在不在，與那時上層最新的設定（只換名單這一項，不動別的）。/ Whether this panel is still there
    // when a save is over, and the parent's settings at that time (only the list is replaced, nothing else).
    const mounted = useRef(true);
    const latest = useRef(values);
    useEffect(() => {
        latest.current = values;
    }, [values]);
    useEffect(() => {
        mounted.current = true;
        return () => { mounted.current = false; };
    }, []);

    // 有一次存完了卻沒人收到結果（發出它的面板那時已經被卸載）：這個面板重新載入，畫面才是伺服器現在的樣子。
    // A save ended with nobody there to take its result (the panel that started it had been unmounted): this panel
    // loads the settings again, so that the screen is what the server holds now.
    useEffect(() => {
        if (!unseen) return;
        saves.set(saves.count, false);
        reload();
        // 只在「有沒人收到的結果」出現時跑。/ Runs only when a result nobody took shows up.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [unseen]);

    const save = async (change: Change, shown: string[]) => {
        if (saves.count > 0) return;
        setSaving(shown);
        saves.set(saves.count + 1, saves.unseen);
        /** 伺服器回的名單；`"unclear"` = 不知道存成什麼；`"unchanged"` = 被拒絕、伺服器沒改。/ The list the server answered with; `"unclear"` = what was saved is not known; `"unchanged"` = refused, the server changed nothing. */
        let done: { list: string } | "unclear" | "unchanged" = "unclear";
        try {
            const res = await apiFetch("/api/site/settings", { method: "POST", body: JSON.stringify({ [KEY]: change }) });
            const answer = await readJson<{ values?: Record<string, unknown> }>(res);
            const answered = answer?.values?.[KEY];
            if (res.ok && typeof answered === "string") {
                done = { list: answered };
                showSuccess(t("settings.updated"));
            } else if (res.status >= 400 && res.status < 500) {
                // 被拒絕（例如不能用的一筆）：伺服器沒改。/ Refused (a bad entry, say): the server changed nothing.
                showError(responseError(res, answer, t("settings.updateFailed")));
                done = "unchanged";
            } else {
                // 5xx 可能已經存了，200 卻沒有名單也一樣不知道。/ A 5xx may have saved it, and a 200 without the list
                // tells as little.
                showError(responseError(res, answer, t("settings.updateFailed")));
            }
        } catch (e: unknown) {
            // 沒收到回應：可能存了、可能沒有。/ No answer: it may or may not have been saved.
            showError(e instanceof Error ? e.message : t("settings.updateFailed"));
        } finally {
            setSaving(null);
            if (mounted.current) {
                // 這個面板還在：自己收。只換名單這一項，上層其他設定照它現在的樣子。/ This panel is still here and takes the
                // result itself: only the list is replaced, the parent's other settings stay as they are now.
                if (done === "unclear") reload();
                else if (done !== "unchanged") onSaved({ ...latest.current, [KEY]: done.list });
                saves.set(saves.count - 1, saves.unseen);
            } else {
                // 已經被卸載：留給現在或之後掛上的面板重新載入（被拒絕的不必，伺服器沒改）。/ Unmounted by now: left for the
                // panel mounted now or later, which loads again (not for a refusal: the server changed nothing).
                saves.set(saves.count - 1, saves.unseen || done !== "unchanged");
            }
        }
    };

    const commit = (raw: string) => {
        if (!raw.trim() || busy) return;
        const r = addEntries(list, raw);
        const failed = r.rejected.length > 0 || r.full;
        setNotice(failed || r.duplicates.length ? { rejected: r.rejected, duplicates: r.duplicates, full: r.full } : null);
        // 沒加成：輸入留著讓人改，每筆之間一個空白（單行輸入框會把換行拿掉，兩筆就黏在一起了）。/ Nothing was added: the
        // input stays to be fixed, one space between entries (a single-line input drops line breaks and would glue two).
        if (failed) {
            setDraft(draftText(raw));
            return;
        }
        setDraft("");
        // 畫面上已經有的也一起送：畫面上的名單可能是舊的，伺服器不一定有，重複的由伺服器自己略過。/ What the screen
        // already shows is sent too: the list on the screen may be old and the server may not have it; the server
        // skips what it does have.
        void save({ add: [...r.added, ...r.duplicates] }, r.list);
    };
    const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
        if (e.key === "Enter" || e.key === "," || e.key === " " || e.key === ";") {
            e.preventDefault();
            commit(draft);
        }
    };
    const onPaste = (e: React.ClipboardEvent<HTMLInputElement>) => {
        const text = e.clipboardData.getData("text");
        if (/[\s,;]/.test(text.trim())) {
            e.preventDefault();
            commit(`${draft} ${text}`);
        }
    };

    const length = storedLength(list);
    const bad = (notice?.rejected.length ?? 0) > 0 || !!notice?.full;
    const check = name.trim() ? checkName(list, name.trim()) : null;

    return (
        <section className="overflow-hidden rounded-xl border border-border/80 bg-card text-card-foreground shadow-card">
            <div className="p-4 sm:px-6 sm:pt-5 sm:pb-4">
                <SectionHeading icon={<Ban />} title={t("siteSettings.tunnel_names_refused.label")} description={t("siteSettings.tunnel_names_refused.description")} />
            </div>

            {!loaded ? (
                <div className="border-t border-border/70 p-4 sm:px-6 sm:py-5">
                    <Callout tone="warning">
                        <span className="block">{t("refusedNames.notLoaded")}</span>
                        <Button type="button" size="sm" variant="outline" className="mt-2" onClick={reload}>
                            <RefreshCw size={14} /> {t("refusedNames.reload")}
                        </Button>
                    </Callout>
                </div>
            ) : (
            <div className="space-y-5 border-t border-border/70 p-4 sm:px-6 sm:py-5">
                <Field
                    label={t("refusedNames.addLabel")}
                    addon={<span className={cn("tabular-nums", (notice?.full || length > REFUSED_MAX) && "text-destructive")}>{t("refusedNames.count", { count: length, max: REFUSED_MAX })}</span>}
                    hint={t("refusedNames.addHint")}
                    error={notice?.full ? t("refusedNames.full", { max: REFUSED_MAX }) : undefined}
                >
                    <div className="flex gap-2">
                        <Input
                            value={draft}
                            onChange={(e) => { setDraft(e.target.value); setNotice(null); }}
                            onKeyDown={onKeyDown}
                            onPaste={onPaste}
                            placeholder="nas.home"
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            disabled={busy}
                            aria-invalid={bad || undefined}
                        />
                        <Button type="button" variant="soft" className="shrink-0" onClick={() => commit(draft)} disabled={!draft.trim() || busy}>
                            <Plus size={15} /> {t("refusedNames.add")}
                        </Button>
                    </div>
                </Field>

                {notice && (notice.rejected.length > 0 || notice.duplicates.length > 0) && (
                    <div className="space-y-1.5 text-sm" role="alert">
                        {notice.rejected.length > 0 && <p className="text-destructive">{t("refusedNames.notAdded")}</p>}
                        {notice.rejected.map((r) => (
                            <p key={r.value} className="break-words text-destructive">{t(WHY[r.reason], { value: r.value })}</p>
                        ))}
                        {notice.duplicates.length > 0 && (
                            <p className="break-words text-muted-foreground">{t("refusedNames.duplicates", { list: notice.duplicates.join(", ") })}</p>
                        )}
                    </div>
                )}

                {list.length > 0 ? (
                    <ul className="flex flex-wrap gap-2" aria-label={t("refusedNames.listLabel")}>
                        {list.map((entry) => (
                            <li key={entry} className="inline-flex max-w-full items-center gap-1 rounded-md bg-muted py-1 pl-2.5 pr-1 text-sm">
                                <span className="min-w-0 break-all font-mono">{entry}</span>
                                <button
                                    type="button"
                                    onClick={() => { setNotice(null); void save({ remove: [entry] }, list.filter((x) => x !== entry)); }}
                                    disabled={busy}
                                    className="grid size-6 shrink-0 place-items-center rounded-sm text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60 disabled:pointer-events-none disabled:opacity-50"
                                    aria-label={t("refusedNames.remove", { name: entry })}
                                    title={t("refusedNames.remove", { name: entry })}
                                >
                                    <X size={14} />
                                </button>
                            </li>
                        ))}
                    </ul>
                ) : (
                    <div className="rounded-lg border border-dashed border-border bg-surface p-4">
                        <p className="text-sm text-foreground">{t("refusedNames.emptyTitle")}</p>
                        <p className="mt-1 text-sm leading-relaxed text-muted-foreground">{t("refusedNames.emptyBody")}</p>
                        <Button type="button" size="sm" variant="outline" className="mt-3" onClick={() => void save({ add: REFUSED_DEFAULT }, REFUSED_DEFAULT)} disabled={busy}>
                            {t("refusedNames.restore")}
                        </Button>
                    </div>
                )}

                <Callout tone="info">{t("refusedNames.keptNote")}</Callout>

                <div className="border-t border-border/70 pt-4">
                    <Field label={t("refusedNames.testLabel")} hint={t("refusedNames.testHint")}>
                        <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="github.com" autoComplete="off" autoCapitalize="none" spellCheck={false} />
                    </Field>
                    {check && (
                        <div className="mt-3 flex flex-wrap items-start gap-x-3 gap-y-1.5 text-sm" role="status">
                            <Chip tone={check.kind === "passes" ? "success" : "warning"}>
                                {t(check.kind === "listed" ? "refusedNames.testListed" : check.kind === "rule" ? "refusedNames.testRule" : "refusedNames.testPasses")}
                            </Chip>
                            <p className="min-w-0 flex-1 basis-56 break-words leading-relaxed text-muted-foreground">
                                {check.kind === "listed" && t("refusedNames.whyListed", { entry: check.entry })}
                                {check.kind === "rule" && <>{ruleText(name.trim()) ?? t("tunnelName.err.empty")} {t("refusedNames.whyRule")}</>}
                                {check.kind === "passes" && t("refusedNames.whyPasses")}
                            </p>
                        </div>
                    )}
                </div>
            </div>
            )}
        </section>
    );
}
