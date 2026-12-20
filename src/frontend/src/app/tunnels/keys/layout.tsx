"use client";

/**
 * SSH 金鑰區的外框：標題列（運作方式 → 說明視窗 / 重新整理 / 新增金鑰）、「開始使用」三步（`KeysStart`：還沒走完才出現）、
 * 兩個分頁——「金鑰」（一把一列，清單 / 對照表，`page.tsx`）與「金鑰群組」（`groups/page.tsx`）——以及共用的資料與視窗
 * （`KeysAreaProvider`）。一把金鑰可以在好幾個群組（多對多），所以群組不再當金鑰清單的分段。`/tunnels/keys/devices` 轉到對照表。
 * The SSH keys area's frame: the header (how it works → explainer / refresh / add key), the getting-started steps
 * (`KeysStart`, until done), two tabs — "Keys" (one row per key, list / matrix, `page.tsx`) and "Key groups"
 * (`groups/page.tsx`) — and the shared data and dialogs (`KeysAreaProvider`). A key may be in several groups
 * (many-to-many), so groups are no longer the key list's sections. `/tunnels/keys/devices` goes to the matrix.
 */
import React, { Suspense, useRef, useState } from "react";
import { usePathname, useRouter } from "next/navigation";
import { Info, Key as KeyIcon, KeyRound, Layers, Plus } from "lucide-react";
import { Segmented } from "@/components/ui/segmented";
import { PageHeader } from "@/components/layout/PageHeader";
import { Button } from "@/components/ui/button";
import { RefreshButton } from "@/components/ui/refresh-button";
import { KeyListExplainerDialog } from "@/components/keys/KeyListExplainer";
import { KeysAreaProvider, useKeysArea } from "@/components/keys/KeysArea";
import { KeysStart } from "@/components/keys/KeysStart";
import { useI18n } from "@/lib/i18n";
import { useFeatures } from "@/hooks/useFeatures";
import { Callout } from "@/components/ui/callout";
import { showStart, startFacts } from "@/lib/keysStart";

/** 分頁上的數量（還沒讀到就不寫）。/ A tab's count (none until read). */
function Count({ n }: { n: number | null }) {
    if (n === null) return null;
    return <span className="ml-1.5 rounded-sm bg-muted px-1.5 font-mono text-xs leading-5 text-muted-foreground tabular-nums">{n}</span>;
}

function KeysShell({ children }: { children: React.ReactNode }) {
    const { t } = useI18n();
    const router = useRouter();
    const tab = usePathname().startsWith("/tunnels/keys/groups") ? "groups" : "keys";
    const { page, keyGroups, tunnelGroups, setAddOpen } = useKeysArea();
    // 「運作方式」跟其他頁面的 info 一樣打開對話框。/ "How it works" opens a dialog like every other page's info.
    const [howOpen, setHowOpen] = useState(false);
    // 「個人 SSH 金鑰」被管理員關掉：看得到、刪得掉現有的，不能新增（筆電經 gateway 也連不上）。
    // Personal keys turned off: existing keys can be seen and deleted, not added (laptop SSH is refused too).
    const keysOn = useFeatures().has("keys.personal");
    // 「開始使用」還在時，下一步的主要按鈕在那裡：標題列這顆退成外框，畫面上只有一顆主色按鈕。
    // While the getting-started block shows, the next step's primary button is there; the header's becomes an outline, so one primary button is on screen.
    const startShown = page.ready && showStart(startFacts(page.keys, page.devices));
    // 重新整理後畫面上的金鑰 / 群組 / 裝置依序淡入。/ After Refresh, the keys / groups / devices on screen fade back in.
    const pageRef = useRef<HTMLDivElement>(null);
    // 一顆鈕重抓這一頁用到的全部：金鑰、裝置矩陣、金鑰群組，以及通道群組（授予對象、新增視窗算群組會到哪裡）。
    // One button re-reads everything the page uses: keys, the matrix, key groups, and tunnel groups (grant targets, where the add dialog says a group reaches).
    const refreshAll = async () => {
        const [ok, , groupsOk] = await Promise.all([page.refresh(), keyGroups.load(), tunnelGroups.load()]);
        // 通道群組讀不到也算沒重新整理好（它會自己再試）。/ Tunnel groups that could not be read count too (they retry by themselves).
        return ok && groupsOk;
    };

    return (
        <div ref={pageRef} className="animate-fade-in-up space-y-6">
            <PageHeader
                icon={<KeyIcon />}
                title={t("keys.title")}
                description={t("keys.subtitle")}
                actions={
                    <>
                        <Button variant="outline" onClick={() => setHowOpen(true)}>
                            <Info size={16} /> {t("keys.how.show")}
                        </Button>
                        <RefreshButton onRefresh={refreshAll} busy={page.loading} ripple={pageRef} label={t("common.refresh")} aria-label={t("keys.refreshAria")} />
                        {keysOn && (
                            <Button variant={startShown ? "outline" : "default"} onClick={() => setAddOpen(true)}>
                                <Plus size={16} />
                                {t("keys.addKey")}
                            </Button>
                        )}
                    </>
                }
            />

            {!keysOn && <Callout tone="warning">{t("access.keysOff")}</Callout>}

            <KeyListExplainerDialog isOpen={howOpen} onClose={() => setHowOpen(false)} />

            <KeysStart />

            <div className="-mx-1 overflow-x-auto px-1 pb-0.5">
                <Segmented
                    kind="tabs"
                    aria-label={t("keys.title")}
                    value={tab}
                    onChange={(v) => v !== tab && router.push(v === "groups" ? "/tunnels/keys/groups" : "/tunnels/keys")}
                    options={[
                        {
                            value: "keys",
                            icon: <KeyRound size={15} />,
                            title: t("keys.tabs.keys"),
                            label: (
                                <>
                                    {t("keys.tabs.keys")}
                                    <Count n={page.ready ? page.keys.length : null} />
                                </>
                            ),
                        },
                        {
                            value: "groups",
                            icon: <Layers size={15} />,
                            title: t("keys.tabs.groups"),
                            label: (
                                <>
                                    {t("keys.tabs.groups")}
                                    <Count n={keyGroups.loaded ? keyGroups.groups.length : null} />
                                </>
                            ),
                        },
                    ]}
                />
            </div>

            {/* 子頁是 Next 串流進來的（lazy）元素；跟上面這些兄弟排在同一層時，React 開發模式會在某些重繪時機把它當成清單裡
                沒有 key 的項目而警告（`?add=…&from=cli` 打開視窗時每次都出現）。給它一個固定的 key；不影響掛載。
                The sub-page arrives as a streamed (lazy) element; beside these siblings React's dev mode takes it, on some
                re-render timings, for a list item without a key and warns (every time `?add=…&from=cli` opened the dialog).
                A fixed key settles it; nothing remounts. */}
            <React.Fragment key="page">{children}</React.Fragment>
        </div>
    );
}

export default function KeysLayout({ children }: { children: React.ReactNode }) {
    // useSearchParams（?device=）需要 Suspense 邊界，否則靜態產生會整頁退回 client render。
    // useSearchParams (?device=) needs a Suspense boundary or static generation bails out for the whole page.
    return (
        <Suspense fallback={null}>
            <KeysAreaProvider>
                <KeysShell>{children}</KeysShell>
            </KeysAreaProvider>
        </Suspense>
    );
}
