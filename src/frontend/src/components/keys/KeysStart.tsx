"use client";

/**
 * 金鑰頁最上面的「開始使用」：一條直線三步——① 加入金鑰 ─ ② 放到裝置 ─ ③ 從電腦連線。每一步是一張可以點的小卡
 * （`StepPath`：做完打勾、名稱下面一行是目前的實際狀況），下面一列只放目前這一步的一句話與一顆按鈕，下一步該做什麼
 * 一眼就知道。狀態都從頁面本來就有的資料算（`lib/keysStart.ts`）；有金鑰、而且放到過裝置或用它連過線之後整塊不再出現，
 * 頁面留給清單——以前第一次來只看到一張密密的表和三個不知道先後的分頁。
 * The Keys page's "getting started", on top: one straight line of three steps — ① add a key ─ ② put it on devices ─
 * ③ connect from your computer. Each step is a clickable tile (`StepPath`: ticked when done, its real state on the
 * line under its name), and the row below holds the current step's one sentence and one button, so what to do next
 * is plain at a glance. Every state comes from data the page already has (`lib/keysStart.ts`); once there is a key
 * that was put on a device or used to connect the block is gone and the page belongs to the list. A first visit used
 * to land on a dense table and three tabs with no order.
 */
import React, { useMemo, useState } from "react";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { keysViewHref, useKeysView } from "@/hooks/useKeysView";
import { ArrowRight, HardDrive, KeyRound, Plus, SquareTerminal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { StepPath, type PathStep } from "@/components/ui/step-path";
import { CommandChip } from "@/components/keys/CommandChip";
import { useKeysArea } from "@/components/keys/KeysArea";
import { useFeatures } from "@/hooks/useFeatures";
import { useI18n } from "@/lib/i18n";
import { formatRelativeTime } from "@/lib/relativeTime";
import { nextStart, showStart, startFacts, startStates, type StartStep } from "@/lib/keysStart";

const PANEL_ID = "keys-start-panel";

export function KeysStart() {
    const { t, locale } = useI18n();
    const [, setView] = useKeysView();
    const router = useRouter();
    const onGroups = usePathname().startsWith("/tunnels/keys/groups");
    const { page, setAddOpen, openDetails } = useKeysArea();
    const keysOn = useFeatures().has("keys.personal");
    const facts = useMemo(() => startFacts(page.keys, page.devices), [page.keys, page.devices]);
    const [picked, setPicked] = useState<StartStep | null>(null);
    // 第一次載完才知道有沒有金鑰；之前不畫，免得閃一下。/ Whether there are keys is known after the first load; nothing is drawn before, to avoid a flash.
    if (!page.ready || !showStart(facts)) return null;

    const next = nextStart(facts);
    const current: StartStep = picked ?? next ?? "connect";
    const states = startStates(facts);
    const steps: PathStep<StartStep>[] = [
        { value: "add", title: t("keys.start.add"), icon: KeyRound, state: states.add, sub: facts.keys > 0 ? t("keys.start.addHave", { count: facts.keys }) : t("keys.start.addSub") },
        {
            value: "place",
            title: t("keys.start.place"),
            icon: HardDrive,
            state: states.place,
            sub: facts.placedKeys > 0 ? t("keys.start.placeHave", { keys: facts.placedKeys, devices: facts.placedDevices }) : facts.devices > 0 ? t("keys.start.placeSub", { count: facts.devices }) : t("keys.start.placeNoDevices"),
        },
        {
            value: "connect",
            title: t("keys.start.connect"),
            icon: SquareTerminal,
            state: states.connect,
            sub: facts.lastUsedAt ? t("keys.start.connectHave", { when: formatRelativeTime(facts.lastUsedAt, locale) }) : t("keys.start.connectSub"),
        },
    ];

    // 只有一把金鑰：直接開它的「裝置」；好幾把：換到對照表挑。/ One key: straight to its Devices tab; several: the matrix.
    // 切到對照表和工具列的切換一樣是取代（不多一筆紀錄，上一頁直接回到來的地方）。/ Switching to the matrix replaces, like the toolbar toggle (Back returns to where you came from).
    // 在「金鑰群組」分頁時先回到「金鑰」分頁的對照表。/ From the Key groups tab, go to the Keys tab's matrix.
    const place = () =>
        page.keys.length === 1 ? openDetails(page.keys[0].id, "devices") : onGroups ? router.push(keysViewHref("/tunnels/keys", window.location.search, "matrix")) : setView("matrix");
    // 該做的那一步的按鈕用主色，其他步用外框。/ The step that is due gets the primary button; the others an outline.
    const variant = current === next ? "default" : "outline";

    let body: React.ReactNode;
    let action: React.ReactNode = null;
    if (current === "add") {
        body =
            facts.keys > 0 ? (
                t("keys.start.addDone", { count: facts.keys })
            ) : (
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
                    <span>{t("keys.start.addBody")}</span>
                    <CommandChip command="cat ~/.ssh/id_ed25519.pub" />
                </span>
            );
        action = keysOn && (
            <Button variant={variant} onClick={() => setAddOpen(true)}>
                <Plus /> {t("keys.addKey")}
            </Button>
        );
    } else if (current === "place") {
        if (facts.keys === 0) body = t("keys.start.placeNeedsKey");
        else if (facts.devices === 0) {
            body = t("keys.start.placeNoDevicesBody");
            action = (
                <Button variant="outline" asChild>
                    <Link href="/tunnels">
                        {t("keys.start.toTunnels")} <ArrowRight />
                    </Link>
                </Button>
            );
        } else {
            body = t("keys.start.placeBody");
            action = (
                <Button variant={variant} onClick={place}>
                    {t("keys.start.placeAction")} <ArrowRight />
                </Button>
            );
        }
    } else {
        body = t("keys.start.connectBody");
        action = (
            <Button variant={variant} asChild>
                <Link href="/tunnels/cheatsheet">
                    {t("keys.start.connectAction")} <ArrowRight />
                </Link>
            </Button>
        );
    }

    return (
        <section aria-label={t("keys.start.title")} className="rounded-xl border border-border bg-card shadow-card" data-testid="keys-start">
            <div className="space-y-3 px-4 pb-3.5 pt-4 sm:px-5">
                <h2 className="text-base leading-snug text-foreground">{t("keys.start.title")}</h2>
                <StepPath steps={steps} value={current} onChange={setPicked} panelId={PANEL_ID} aria-label={t("keys.start.title")} />
            </div>
            <div id={PANEL_ID} role="tabpanel" className="flex flex-wrap items-center gap-x-4 gap-y-3 border-t border-border px-4 py-3.5 sm:px-5">
                <div className="min-w-0 flex-[1_1_20rem] text-sm leading-relaxed text-muted-foreground">{body}</div>
                {action && <div className="ml-auto shrink-0">{action}</div>}
            </div>
        </section>
    );
}
