"use client";

/**
 * 指令速查頁：一頁看完，不分步驟，一次看一件事。最上面搜尋；一列選裝置 / 帳號與用什麼跑（telepy、~/.ssh/config 或
 * 單行 ssh），同一張卡片的最後一行說設定好了沒（沒好才需要點開：就緒圖 + 清單在對話框裡）。左邊是一棵清單
 * （`SheetRail`，`lib/sheetTree.ts`）：一個功能一列——埠轉發、VPN、檔案…——打開的那個底下是它能做的每一件事，填空任務
 * 在前、CLI 的範例在後。右邊立刻是那一件事的卡片：任務是填空句與指令（跟著每次修改變）、另一種工具的寫法、接著做
 * 什麼；範例是指令（逐段說明）、跑起來長這樣、說明（`ExampleCard`）。示意圖與選項收合在下面。telepy 的指令就是 CLI
 * 自己的範例（`src/cli/src/examples/catalogue.rs`，`forwardRecipes.test.ts` 比對），不是另一份。隧道在 ?tunnel=<id>，跑法 ?way=，
 * 任務與數值 ?recipe=，範例 ?example=，功能 ?topic=（開它的第一件事）。
 * The command sheet on one page, no steps, one thing at a time. Search on top; one row picks the device / account and
 * what runs it (telepy, ~/.ssh/config or a one-line ssh), and the same card's last line says whether setup is done
 * (the readiness diagram and the checklist open in a dialog only when needed). On the left is one tree (`SheetRail`,
 * `lib/sheetTree.ts`): a row per feature — port forwarding, VPN, files… — and under the open one everything it can do,
 * fill-in tasks first, the CLI's examples after. The right side is at once that item's card: a task is its fill-in
 * sentence and command (following every edit), the other tool's form and what to do next; an example is its command
 * (explained part by part), what a run looks like, and its note (`ExampleCard`). The picture and the options are
 * folded below. The telepy commands are the CLI's own examples (`src/cli/src/examples/catalogue.rs`, compared by
 * `forwardRecipes.test.ts`), not another copy. Tunnel in ?tunnel=<id>, the way in ?way=, task and values in ?recipe=,
 * an example in ?example=, a feature in ?topic= (opens its first item).
 */
import { SelectBox } from "@/components/ui/select-box";
import { tunnelOption } from "@/components/tunnels/tunnelOption";
import React, { Suspense, useId, useMemo, useState } from "react";
import Link from "next/link";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { ArrowLeft, ArrowRight, ChevronDown, Cpu, Download, Info, Lightbulb, ListTree, Plus, Repeat, Route, Scale, Settings2, SlidersHorizontal, SquareTerminal, type LucideIcon } from "lucide-react";
import { ForwardKinds, type ForwardValues } from "@/components/flow/ForwardKinds";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/switch";
import { PageHeader } from "@/components/layout/PageHeader";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { TunnelScene } from "@/components/cheatsheet/TunnelScene";
import { sceneFor } from "@/components/cheatsheet/sceneSpec";
import { InlineCommand, MiniCommand } from "@/components/cheatsheet/CommandView";
import { CommandExplainer, TaskRun } from "@/components/cheatsheet/CommandExplainer";
import { fieldSegments, segmentFields, taskOutput } from "@/lib/taskOutput";
import { SetupGuide } from "@/components/cheatsheet/SetupGuide";
import { ReadinessPath } from "@/components/cheatsheet/ReadinessPath";
import { SHEET_CATALOGUE, SheetResults, SheetSearchBox, type WayFilter } from "@/components/cheatsheet/SheetSearch";
import { CiActionsCard, ExampleCard } from "@/components/cheatsheet/ExampleCard";
import { SheetPicker, SheetRail } from "@/components/cheatsheet/SheetRail";
import { TopicPath } from "@/components/cheatsheet/TopicPath";
import { FlagText } from "@/components/ui/flag-text";
import { topicIntro } from "@/lib/cliGuide";
import { topicWhat } from "@/lib/topicScenes";
import { GUIDES, findItem, guideOf, neighbour, sheetTree, startItem, type GuideId, type SheetItem } from "@/lib/sheetTree";
import { CliGuide } from "@/components/cheatsheet/CliGuide";
import { useAuth } from "@/lib/auth";
import { hasFeature } from "@/lib/features";
import { WayMarks } from "@/components/cheatsheet/WayMarks";
import { WaysDialog, type WaysTab } from "@/components/cheatsheet/WaysDialog";
import { TASK_FAMILY, TOPIC_FAMILY } from "@/lib/toolOverlap";
import type { CliTopicId } from "@/lib/cliExamples.gen";
import { useCheatsheetPage } from "@/hooks/useCheatsheetPage";
import { useFitToViewport } from "@/hooks/useFitToViewport";
import { useCliContext } from "@/hooks/useCliContext";
import { useSetupChecklist, type SetupStepId } from "@/hooks/useSetupChecklist";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import {
    LOCAL_PRESETS,
    RECIPES,
    RECIPE_BY_ID,
    CONNECT_MODES,
    buildSegments,
    forwardSpec,
    isValidHost,
    isValidPort,
    recipeWays,
    resolveParams,
    segmentsToString,
    shellSegments,
    telepyJumpTarget,
    type ConnectMode,
    type FieldDef,
    type ForwardOptions,
    type RecipeId,
    type RecipeParams,
} from "@/lib/forwardRecipes";

const CARD = "rounded-xl border border-border bg-card shadow-card";

/** 左邊那棵清單：功能 → 能做的每一件事。/ The tree on the left: features → everything each can do. */
const TREE = sheetTree(SHEET_CATALOGUE);

/** 這些埠多半是網頁服務，「接著」直接給可點的網址。/ Ports that are usually web apps get a clickable URL. */
const WEB_PORTS = new Set(["80", "443", "3000", "3001", "4200", "5000", "5173", "8000", "8080", "8123", "8443", "8888", "9000"]);

const TIPS = ["sheet.tip.deviceKey", "sheet.tip.lowPorts", "sheet.tip.inUse", "sheet.tip.windows", "sheet.tip.forwarding", "sheet.tip.gatewayPorts"] as const;

function Segmented<T extends string>({ value, options, onChange, ariaLabel }: {
    value: T;
    options: { value: T; label: string; title?: string }[];
    onChange: (v: T) => void;
    ariaLabel: string;
}) {
    return (
        // 窄螢幕上換行，不被卡片裁掉（三種跑法的日文名稱放不進一列）。/ Wraps on narrow screens instead of being clipped.
        <div className="inline-flex max-w-full flex-wrap rounded-lg border border-border bg-muted/40 p-0.5" role="group" aria-label={ariaLabel}>
            {options.map((o) => (
                <button
                    key={o.value}
                    type="button"
                    aria-pressed={value === o.value}
                    title={o.title}
                    onClick={() => onChange(o.value)}
                    className={cn(
                        "h-8 rounded-md px-3 text-xs font-medium transition-colors whitespace-nowrap",
                        value === o.value ? "bg-background text-foreground shadow-sm ring-1 ring-border" : "text-muted-foreground hover:text-foreground"
                    )}
                >
                    {o.label}
                </button>
            ))}
        </div>
    );
}

/** 句子裡的填空格。/ A fill-in blank inside the sentence. */
function Blank({ field, value, onChange, lit = false, onFocusChange }: { field: FieldDef; value: string; onChange: (v: string) => void; lit?: boolean; onFocusChange?: (focused: boolean) => void }) {
    const { t } = useI18n();
    const trimmed = value.trim();
    const invalid = trimmed !== "" && ((field.kind === "port" && !isValidPort(trimmed)) || (field.key === "lanHost" && !isValidHost(trimmed)));
    const width = Math.min(Math.max(value.length, field.kind === "port" ? 3 : 4), 26) + 2.5;
    return (
        <input
            value={value}
            onChange={(e) => onChange(e.target.value)}
            onFocus={() => onFocusChange?.(true)}
            onBlur={() => onFocusChange?.(false)}
            aria-label={t(field.label)}
            title={t(field.label)}
            aria-invalid={invalid || undefined}
            inputMode={field.kind === "port" ? "numeric" : undefined}
            spellCheck={false}
            autoComplete="off"
            style={{ width: `${width}ch` }}
            className={cn(
                "mx-0.5 inline-block h-7 rounded-md border border-dashed px-1.5 text-center align-middle font-mono text-sm font-semibold shadow-xs transition-colors",
                "focus:border-solid focus:outline-none focus:ring-2 focus:ring-ring/30",
                invalid ? "border-destructive bg-destructive/5 text-destructive" : "border-primary/50 bg-background text-primary hover:border-primary",
                // 指令裡指到的那一段用到這一格。/ The part of the command being pointed at uses this blank.
                lit && "border-solid border-primary ring-2 ring-primary/40"
            )}
        />
    );
}

function Disclosure({ icon: Icon, title, children, defaultOpen = false }: { icon: LucideIcon; title: string; children: React.ReactNode; defaultOpen?: boolean }) {
    return (
        <details className={cn(CARD, "group overflow-hidden")} open={defaultOpen}>
            <summary className="flex cursor-pointer list-none items-center gap-2.5 px-4 py-3 text-sm font-medium text-foreground transition-colors hover:bg-muted/40 [&::-webkit-details-marker]:hidden">
                <Icon size={16} className="text-primary" aria-hidden />
                <span className="flex-1">{title}</span>
                <ChevronDown size={16} className="text-muted-foreground transition-transform group-open:rotate-180" aria-hidden />
            </summary>
            <div className="border-t border-border px-4 py-4">{children}</div>
        </details>
    );
}

function CheatsheetInner() {
    const { t, tn } = useI18n();
    const { state, actions } = useCheatsheetPage();
    const { tunnels, loadingTunnels, portsMap, selected, online, keyCount, config, usernameId, hasTargetUser, target, mode, cliSignIns } = state;

    // 深連結：?recipe=<id> 選定任務，該任務的欄位可用同名參數帶入（例如網路拓撲頁的 jump + lanHost/lanUser/lanPort）。
    // Deep link: ?recipe=<id> picks the task and same-named params prefill its fields (e.g. jump from the network page).
    const searchParams = useSearchParams();
    // VPN 以前是一個任務、用 scope 選範圍：舊連結指定了網段（或 scope=network）就是現在的「連一個網段」。
    // The VPN used to be one task with a scope: an old link naming a network (or scope=network) is now "one network".
    const askedRecipe = searchParams.get("recipe");
    const deepRecipe = askedRecipe === "vpn" && searchParams.get("scope") !== "all" && (searchParams.get("network") || searchParams.get("scope") === "network") ? "vpnNet" : askedRecipe;
    const deepLinked = deepRecipe !== null && deepRecipe in RECIPE_BY_ID;
    // 右邊顯示哪一件事（任務、範例或 GitHub Actions 範本）。`recipe` 是最後選的那個任務：顯示範例時，任務的數值還留著。
    // What the right side shows (a task, an example or the GitHub Actions template). `recipe` is the task picked last: its values stay while an example is shown.
    const [shown, setShown] = useState<string>(() => startItem(TREE, { recipe: deepRecipe, example: searchParams.get("example"), topic: searchParams.get("topic") }).id);
    const current = findItem(TREE, shown) ?? TREE[0].items[0];
    // telepy CLI 的說明（安裝與登入、所有指令、疑難排解）顯示在同一個位置：`?guide=<id>`。網址變了（同一頁裡的連結、
    // 上一頁）就跟著換；自己點的也寫回網址，所以同一個連結再點一次還是有用。CLI 的功能都被關掉時不提供。
    // The telepy CLI's guide (install and sign in, all commands, troubleshooting) shows in the same place: `?guide=<id>`.
    // It follows the URL (a link on this very page, Back), and a pick is written back to the URL, so the same link
    // works a second time. Not offered while the CLI's features are all off.
    const router = useRouter();
    const pathname = usePathname();
    const { user } = useAuth();
    const guides: readonly GuideId[] = hasFeature(user, "mcp.connect") || hasFeature(user, "api.tokens") ? GUIDES : [];
    const guideParam = searchParams.get("guide");
    const [guideState, setGuideState] = useState<GuideId | null>(() => guideOf(guideParam));
    const [seenGuideParam, setSeenGuideParam] = useState(guideParam);
    const guide = guideState !== null && guides.includes(guideState) ? guideState : null;
    const writeGuide = (next: GuideId | null) => {
        setGuideState(next);
        const qs = new URLSearchParams(searchParams.toString());
        if (next) qs.set("guide", next);
        else qs.delete("guide");
        setSeenGuideParam(next);
        const q = qs.toString();
        router.replace(q ? `${pathname}?${q}` : pathname, { scroll: false });
    };
    const [recipe, setRecipe] = useState<RecipeId>(() => (deepLinked ? (deepRecipe as RecipeId) : current.recipe ?? "local"));
    const [paramsById, setParamsById] = useState<Record<RecipeId, RecipeParams>>(() => {
        const all = Object.fromEntries(RECIPES.map((r) => [r.id, { ...r.defaults }])) as Record<RecipeId, RecipeParams>;
        if (deepLinked) {
            for (const f of RECIPE_BY_ID[deepRecipe as RecipeId].fields) {
                const v = searchParams.get(f.key);
                if (v) all[deepRecipe as RecipeId][f.key] = v;
            }
        }
        return all;
    });
    const [options, setOptions] = useState<ForwardOptions>({ background: false, keepAlive: false, exitOnFailure: false });
    const checklist = useSetupChecklist({
        tunnelId: selected?.id ?? null,
        username: hasTargetUser && target ? target.username : null,
        keyCount,
        online,
        mode,
        cliSignIns,
    });

    // 範例填的「你的東西」：跟 CLI 頁同一份（標籤、群組、片段也填，不只通道與帳號）。
    // What fills the examples: the same as the CLI page (labels, groups and snippets too, not only the tunnel and account).
    const cliContext = useCliContext(tunnels, selected, hasTargetUser && target ? target.username : null);

    const setupLoading = checklist.steps.some((s) => s.state === "loading");
    const [openRequest, setOpenRequest] = useState<{ id: SetupStepId; n: number } | null>(null);
    // `?compare=ways|reach|files|run` 直接打開比較對話框的那一頁。/ `?compare=…` opens the comparison dialog on that tab.
    const compareParam = (["ways", "reach", "files", "run"] as const).find((v) => v === searchParams.get("compare")) ?? null;
    const [dialog, setDialog] = useState<"all" | "tips" | "directions" | "ways" | "setup" | null>(compareParam ? "ways" : null);
    // 網址換了說明（設定對話框裡的「安裝 telepy」、上一頁）：跟著換，並把開著的對話框關掉。
    // The URL changed the guide (the setup dialog's "Install telepy", Back): follow it, and close the open dialog.
    if (guideParam !== seenGuideParam) {
        setSeenGuideParam(guideParam);
        setGuideState(guideOf(guideParam));
        if (guideOf(guideParam)) setDialog(null);
    }
    // 「telepy 還是 ssh？」開在哪一頁：按鈕從任務或主題來時，直接開在那一組工具。/ Which tab the comparison opens on: from a task or a topic, straight on its family of tools.
    const [waysTab, setWaysTab] = useState<WaysTab>(compareParam ?? "ways");
    const openWays = (tab: WaysTab) => {
        setWaysTab(tab);
        setDialog("ways");
    };
    // 搜尋：有字的時候，結果清單取代下面的清單與卡片。`?q=` 可以帶著搜尋進來。
    // Search: while there is a query the result list replaces the tree and the card. `?q=` opens with one.
    const [query, setQuery] = useState(() => searchParams.get("q") ?? "");
    const [wayFilter, setWayFilter] = useState<WayFilter>("all");
    const searching = query.trim() !== "";
    const leaveSearch = () => {
        setQuery("");
        setWayFilter("all");
    };
    const headId = useId();
    // 指令解說指到哪一段、填空句正在編輯哪一格（兩邊互相點亮）。/ The part the explainer points at and the blank being edited (each lights the other).
    const [activeSeg, setActiveSeg] = useState<number | null>(null);
    const [editing, setEditing] = useState<string | null>(null);

    const def = RECIPE_BY_ID[recipe];
    const params = paramsById[recipe];
    const resolved = resolveParams(recipe, params);
    const setParam = (key: string, value: string) => {
        setParamsById((prev) => ({ ...prev, [recipe]: { ...prev[recipe], [key]: value } }));
    };

    const segments = useMemo(() => (target ? buildSegments(recipe, params, target, options) : []), [recipe, params, target, options]);
    const scene = useMemo(() => (target ? sceneFor(recipe, params, target, t) : null), [recipe, params, target, t]);

    // 左邊那一欄的底邊永遠在畫面裡（還沒黏住時也是）。/ The left column's bottom edge stays on screen (before it sticks too).
    const railColumn = useFitToViewport();

    // 選預設隧道的那一瞬間 target 還是 null：先顯示載入中，別閃出「沒有通道」。
    // target is briefly null while the default tunnel is being picked: keep the spinner instead of flashing "no tunnels".
    if (loadingTunnels || (tunnels.length > 0 && !target)) {
        return (
            <div className="flex flex-col items-center justify-center p-16 text-muted-foreground">
                <div className="mb-4 h-8 w-8 animate-spin rounded-full border-b-2 border-primary" />
                {t("common.loading")}
            </div>
        );
    }

    if (tunnels.length === 0 || !target) {
        return (
            <div className="space-y-6 animate-fade-in-up">
                <PageHeader icon={<SquareTerminal />} title={t("sheet.title")} description={t("sheet.subtitle")} />
                <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-border bg-card p-16 text-center">
                    <SquareTerminal size={40} className="mb-4 text-muted-foreground/60" aria-hidden />
                    <h3 className="text-xl font-semibold tracking-tight text-foreground">{t("sheet.emptyTitle")}</h3>
                    <p className="mt-2 max-w-sm text-sm text-muted-foreground">{t("sheet.emptyBody")}</p>
                    <Button asChild className="mt-6">
                        <Link href="/tunnels/create" prefetch={false}>
                            <Plus size={16} />
                            {t("tunnels.create")}
                        </Link>
                    </Button>
                </div>
            </div>
        );
    }

    // 指令解說與填空句的連動：指令裡指到哪一段 → 亮它用到的空格；正在編輯哪一格 → 亮指令裡有它的那幾段。
    // The explainer and the sentence, linked: the part pointed at lights the blanks it uses; the blank being edited lights the parts it is in.
    const litFields = activeSeg !== null && segments[activeSeg] ? segmentFields(segments[activeSeg], def.fields, resolved) : [];
    const litSegments = editing ? fieldSegments(editing, segments, def.fields, resolved) : [];
    const telepyWay = mode === "telepy";
    // 句子與圖裡的裝置名：telepy 用通道名，ssh 用 ~/.ssh/config 的別名。/ The device name: the tunnel for telepy, the Host alias for ssh.
    const alias = telepyWay ? target.tunnel : target.alias;
    const needsSetup = checklist.current !== null;
    const code = (s: string) => <code className="rounded-md bg-background px-1.5 py-0.5 font-mono text-[0.9em] text-foreground ring-1 ring-border">{s}</code>;
    const field = (key: string) => def.fields.find((f) => f.key === key)!;
    const blank = (key: string) => <Blank field={field(key)} value={params[key] ?? ""} onChange={(v) => setParam(key, v)} lit={litFields.includes(key)} onFocusChange={(f) => setEditing((cur) => (f ? key : cur === key ? null : cur))} />;
    const device = (
        <span className="mx-0.5 inline-flex h-7 items-center gap-1 rounded-md bg-primary/10 px-2 align-middle text-sm font-semibold text-primary">
            <Cpu size={14} aria-hidden />{alias}
        </span>
    );
    const upload = resolved.direction !== "download";
    const tool = (
        <button
            type="button"
            onClick={() => setParam("tool", resolved.tool === "rsync" ? "scp" : "rsync")}
            title={t("sheet.field.tool")}
            className="mx-0.5 inline-flex h-7 items-center gap-1 rounded-md border border-dashed border-primary/50 bg-background px-2 align-middle font-mono text-sm font-semibold text-primary shadow-xs hover:border-primary"
        >
            {resolved.tool}
            <Repeat size={12} aria-hidden />
        </button>
    );

    const sentence = (() => {
        switch (recipe) {
            case "local": return tn("sheet.sentence.local", { device, remotePort: blank("remotePort"), localPort: blank("localPort") });
            case "lan": return tn("sheet.sentence.lan", { device, lanHost: blank("lanHost"), lanPort: blank("lanPort"), localPort: blank("localPort") });
            case "socks": return tn("sheet.sentence.socks", { device, localPort: blank("localPort") });
            case "remote": return tn("sheet.sentence.remote", { device, localPort: blank("localPort"), devicePort: blank("devicePort") });
            case "jump": return tn("sheet.sentence.jump", { device, lanUser: blank("lanUser"), lanHost: blank("lanHost"), lanPort: blank("lanPort") });
            case "copy": return tn(upload ? "sheet.sentence.copyUp" : "sheet.sentence.copyDown", { device, localPath: blank("localPath"), remotePath: blank("remotePath"), tool });
            case "rustdesk": return tn("sheet.sentence.rustdesk", { device, lanHost: blank("lanHost"), remotePort: blank("remotePort"), localPort: blank("localPort") });
            case "vpn": return tn("sheet.sentence.vpnAll", { device });
            case "vpnNet": return tn("sheet.sentence.vpn", { device, network: blank("network") });
        }
    })();

    const caption = (() => {
        const name = <strong className="font-semibold text-foreground">{alias}</strong>;
        switch (recipe) {
            case "local": return tn("sheet.caption.local", { you: code(`localhost:${resolved.localPort}`), port: code(resolved.remotePort), alias: name });
            case "lan": return tn("sheet.caption.lan", { you: code(`localhost:${resolved.localPort}`), target: code(`${resolved.lanHost}:${resolved.lanPort}`), alias: name });
            case "socks": return tn("sheet.caption.socks", { you: code(`localhost:${resolved.localPort}`), alias: name });
            case "remote": return tn("sheet.caption.remote", { device: code(`localhost:${resolved.devicePort}`), you: code(`localhost:${resolved.localPort}`), alias: name });
            case "jump": return tn("sheet.caption.jump", { target: code(`${resolved.lanUser}@${resolved.lanHost}`), alias: name });
            case "copy": return tn(upload ? "sheet.caption.copyUp" : "sheet.caption.copyDown", { from: code(upload ? resolved.localPath : resolved.remotePath), to: code(upload ? resolved.remotePath : resolved.localPath), alias: name });
            case "rustdesk": return tn("sheet.caption.rustdesk", { you: code(`127.0.0.1:${resolved.localPort}`), target: code(`${resolved.lanHost}:${resolved.remotePort}`), alias: name });
            case "vpn": return tn("sheet.caption.vpnAll", { alias: name });
            case "vpnNet": return tn("sheet.caption.vpn", { network: code(resolved.network), alias: name });
        }
    })();

    const webNext = (port: string, localPort: string) => {
        if (WEB_PORTS.has(port)) {
            const url = `${port === "443" || port === "8443" ? "https" : "http"}://localhost:${localPort}`;
            return tn("sheet.next.openUrl", {
                url: <a href={url} target="_blank" rel="noopener noreferrer" className="font-mono font-semibold text-primary underline-offset-4 wrap-anywhere hover:underline">{url}</a>,
            });
        }
        return tn("sheet.next.connectTo", { addr: code(`localhost:${localPort}`) });
    };

    const next = (() => {
        switch (recipe) {
            case "local":
            case "lan": {
                const web = webNext(recipe === "local" ? resolved.remotePort : resolved.lanPort, resolved.localPort);
                return (
                    <>
                        {telepyWay && <p>{tn("sheet.next.telepyForward", { open: code("--open") })}</p>}
                        <p>{web}</p>
                    </>
                );
            }
            case "socks":
                return (
                    <>
                        <p>{tn("sheet.next.socks", { addr: code(`localhost:${resolved.localPort}`) })}</p>
                        <p className="text-xs">{t("sheet.next.socksTest")}</p>
                        <MiniCommand command={`curl --socks5-hostname localhost:${resolved.localPort} https://ifconfig.me`} />
                    </>
                );
            case "remote":
                return (
                    <>
                        <p>{t("sheet.next.remote")}</p>
                        <MiniCommand command={`curl http://localhost:${resolved.devicePort}`} />
                    </>
                );
            // 走裝置自己的 ssh 時（telepy 跑法也會：主機填的是名稱），登入的是裝置，不是這台電腦。/ Through the device's own ssh (the telepy way too, for a host given by name) it is the device that signs in, not this computer.
            case "jump": return <p>{t(telepyWay && telepyJumpTarget(resolved, target) ? "sheet.next.telepyJump" : "sheet.next.jump")}</p>;
            case "copy": return null;
            case "rustdesk": return <p>{tn("sheet.next.rustdesk", { addr: code(resolved.localPort === "21118" ? "127.0.0.1" : `127.0.0.1:${resolved.localPort}`) })}</p>;
            case "vpn":
            case "vpnNet":
                return (
                    <>
                        {!telepyWay && <p>{t("sheet.next.vpnTelepyOnly")}</p>}
                        <p>{t(recipe === "vpn" ? "sheet.next.vpnAll" : "sheet.next.telepyVpn")}</p>
                        <p className="text-xs">{tn("sheet.next.vpnCheck", { check: code("--check") })}</p>
                    </>
                );
        }
    })();

    const spec = forwardSpec(recipe, params);
    const anyInvalid = def.fields.some((f) => {
        const v = (params[f.key] ?? "").trim();
        return v !== "" && ((f.kind === "port" && !isValidPort(v)) || (f.key === "lanHost" && !isValidHost(v)));
    });

    const refRows = [
        { label: t("sheet.ref.shell"), segments: shellSegments(target) },
        { label: t("sheet.ref.exec"), segments: shellSegments(target, "uptime") },
        ...RECIPES.map((r) => ({ label: t(r.title), segments: buildSegments(r.id, paramsById[r.id], target, options) })),
    ];

    // ---------------------------------------------------------------- page
    const wayLabel = (m: ConnectMode) => t(m === "telepy" ? "sheet.modeTelepy" : m === "alias" ? "sheet.modeAlias" : "sheet.modeDirect");
    const wayHint = (m: ConnectMode) => t(m === "telepy" ? "sheet.way.telepyHint" : m === "alias" ? "sheet.way.aliasHint" : "sheet.way.directHint");
    const account = hasTargetUser ? target.username : null;
    const pick = (item: SheetItem) => {
        leaveSearch();
        setDialog(null);
        setShown(item.id);
        if (item.recipe) setRecipe(item.recipe);
        if (guide !== null || guideParam !== null) writeGuide(null);
    };
    const openGuide = (g: GuideId) => {
        leaveSearch();
        setDialog(null);
        writeGuide(g);
    };
    const pickTask = (id: RecipeId) => pick(findItem(TREE, `task:${id}`)!);
    const pickEntry = (id: string) => {
        const item = findItem(TREE, id);
        if (item) pick(item);
    };
    // 功能 = 開它的第一件事。/ A feature opens on its first item.
    const browse = (id: CliTopicId) => pick(startItem(TREE, { topic: id }));
    // 另一種工具的同一件事（並排看）：telepy ↔ ~/.ssh/config 的 ssh。/ The same task with the other tool, side by side.
    const otherMode: ConnectMode = telepyWay ? "alias" : "telepy";
    const otherSegments = def.telepyOnly ? null : buildSegments(recipe, params, { ...target, mode: otherMode }, options);
    // 「這些工具差在哪」開在哪一組：任務看任務，範例看它的功能。/ Which family the comparison opens on: the task's, or an example's feature's.
    const family = current.kind === "task" ? TASK_FAMILY[recipe] : TOPIC_FAMILY[current.topic];
    // 這張卡片的指令要用 telepy（選了 telepy 的跑法，或它是 CLI 的範例），而 telepy 還沒在這個帳號登入過：提示怎麼裝。
    // This card's command needs telepy (the telepy way is picked, or it is a CLI example) and telepy hasn't signed in for this account yet: say how to install it.
    const needsCli = guides.length > 0 && !setupLoading && !checklist.cliReady && (current.kind !== "task" || telepyWay);
    const before = neighbour(TREE, current.id, -1);
    const after = neighbour(TREE, current.id, 1);
    // 方向圖用目前填的數字（埠轉發的三種各取對應任務的值）。/ The direction diagram with the numbers filled in.
    const fwd = (id: RecipeId) => resolveParams(id, paramsById[id]);
    const forwardValues: ForwardValues = {
        local: recipe === "lan" ? { local: fwd("lan").localPort, host: fwd("lan").lanHost, port: fwd("lan").lanPort } : recipe === "rustdesk" ? { local: fwd("rustdesk").localPort, host: fwd("rustdesk").lanHost, port: fwd("rustdesk").remotePort } : { local: fwd("local").localPort, host: "localhost", port: fwd("local").remotePort },
        remote: { remote: fwd("remote").devicePort, local: fwd("remote").localPort },
        socks: { local: fwd("socks").localPort },
    };
    // 最上面一列：裝置、帳號、用什麼跑；下面一行說設定好了沒。/ The top row: device, account, what runs it; one line on setup below.
    const topBar = (
        <section className={cn(CARD, "px-4 py-3.5")} aria-label={t("sheet.device")}>
            <div className="flex flex-wrap items-end gap-x-4 gap-y-3">
                <Field label={t("sheet.device")} className="w-full sm:w-72">
                    <SelectBox value={selected ? selected.id : ""} onValueChange={(v) => actions.setTunnel(Number(v))} className="h-10 w-full" aria-label={t("sheet.device")}>
                        {tunnels.map((tn) => tunnelOption({ id: tn.id, name: tn.host_friendly_name, port: tn.reverse_port, online: portsMap[String(tn.reverse_port)] === true }))}
                    </SelectBox>
                </Field>
                {config && config.usernames.length > 1 && (
                    <Field label={t("sheet.targetUser")} className="w-full sm:w-48">
                        <Select value={usernameId !== null ? String(usernameId) : ""} onValueChange={(v) => actions.setUsernameId(Number(v))}>
                            <SelectTrigger className="h-10 w-full font-mono text-sm" aria-label={t("sheet.targetUser")}>
                                <SelectValue />
                            </SelectTrigger>
                            <SelectContent>
                                {config.usernames.map((u) => (
                                    <SelectItem key={u.id} value={String(u.id)} className="font-mono">{u.username}</SelectItem>
                                ))}
                            </SelectContent>
                        </Select>
                    </Field>
                )}
                <Field label={t("sheet.way.runWith")} className="max-w-full min-w-0">
                    <div className="flex min-h-10 max-w-full items-center">
                        <Segmented<ConnectMode> value={mode} onChange={actions.setMode} ariaLabel={t("sheet.way.title")} options={CONNECT_MODES.map((m) => ({ value: m, label: wayLabel(m), title: wayHint(m) }))} />
                    </div>
                </Field>
            </div>
            {config && !hasTargetUser && <Callout tone="warning" className="mt-3">{t("sheet.noTargetUser")}</Callout>}
            {/* 一行：這種跑法是什麼，右邊是設定好了沒。/ One line: what this way is, and on the right whether setup is done. */}
            <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1.5 border-t border-border pt-2.5">
                {/* 手機上不佔這一段：每個選項的 title 也是同一句。/ Not on phones: each choice's title says the same. */}
                <p className="min-w-0 flex-[1_1_18rem] text-xs leading-relaxed text-muted-foreground max-sm:hidden">{wayHint(mode)}</p>
                <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1 text-sm" role="status">
                    {setupLoading ? (
                        <>
                            <span className="size-3.5 animate-spin rounded-full border-b-2 border-muted-foreground" aria-hidden />
                            <span className="text-muted-foreground">{t("sheet.ready.checking")}</span>
                        </>
                    ) : (
                        <>
                            <span className="flex min-w-0 items-baseline gap-2 text-foreground">
                                <span className={cn("size-2 shrink-0 -translate-y-px rounded-full", needsSetup ? "bg-warning" : "bg-success")} aria-hidden />
                                {needsSetup ? t("sheet.ready.left", { left: checklist.total - checklist.done, total: checklist.total }) : t("sheet.ready.allSet")}
                            </span>
                            <Button variant={needsSetup ? "outline" : "ghost"} size="sm" onClick={() => setDialog("setup")}>
                                <Settings2 size={15} /> {t(needsSetup ? "sheet.ready.open" : "sheet.ready.review")}
                            </Button>
                        </>
                    )}
                </div>
            </div>
        </section>
    );

    // 卡片最下面：同一個功能的上一件 / 下一件，與終端機裡的同一份範例。/ The card's last row: the item before / after in the feature, and the same examples in the terminal.
    const cardFooter = (
        <footer className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-t border-border pt-3 text-xs text-muted-foreground">
            <span className="min-w-0 flex-[1_1_12rem]">{tn("cli.ex.inTerminal", { cmd: <code className="font-mono text-foreground">telepy examples {current.topic}</code> })}</span>
            <span className="flex shrink-0 items-center gap-1">
                <Button variant="ghost" size="sm" disabled={!before} onClick={() => before && pick(before)} title={before ? t(before.title) : undefined}>
                    <ArrowLeft size={15} /> {t("sheet.nav.prev")}
                </Button>
                <Button variant="ghost" size="sm" disabled={!after} onClick={() => after && pick(after)} title={after ? t(after.title) : undefined}>
                    {t("sheet.nav.next")} <ArrowRight size={15} />
                </Button>
            </span>
        </footer>
    );

    // 右邊：這件事的填空句、指令、接著做什麼。/ The right side: this task's sentence, its command and what to do next.
    const commandCard = (
        <section className={cn(CARD, "min-w-0 space-y-4 p-4 sm:p-5")} aria-labelledby={headId}>
            <header className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
                <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <h2 id={headId} className="text-lg font-semibold tracking-tight text-foreground">{t(def.title)}</h2>
                        <WayMarks ways={recipeWays(def)} />
                    </div>
                    <p className="text-sm text-muted-foreground">{t("sheet.fillHint")}</p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                    {recipe === "copy" && (
                        <Segmented
                            value={upload ? "upload" : "download"}
                            onChange={(v) => setParam("direction", v)}
                            ariaLabel={t("sheet.field.direction")}
                            options={[
                                { value: "upload", label: t("sheet.field.upload") },
                                { value: "download", label: t("sheet.field.download") },
                            ]}
                        />
                    )}
                    {def.group === "forward" && (
                        <Button variant="ghost" size="sm" onClick={() => setDialog("directions")}>
                            <Info size={15} /> {t("sheet.group.which")}
                        </Button>
                    )}
                </div>
            </header>
            {/* 填空與指令放在一起：改一個數字，下面的指令馬上跟著變。/ The blanks and the command together: edit a number, the command follows. */}
            <div className="rounded-xl border border-border bg-muted/30 px-4 py-2.5">
                <p className="text-[1rem] leading-9 text-foreground">{sentence}</p>
                {anyInvalid && <p className="pb-1 text-xs text-destructive">{t("sheet.field.invalidPort")}</p>}
                {recipe === "local" && (
                    <div className="mt-1.5 flex flex-wrap items-center gap-1.5 border-t border-border/70 pt-2.5 pb-0.5">
                        <span className="mr-0.5 text-[0.75rem] text-muted-foreground">{t("sheet.presets")}</span>
                        {LOCAL_PRESETS.map((p) => {
                            const active = resolved.remotePort === p.remotePort && resolved.localPort === p.localPort;
                            return (
                                <button
                                    key={p.label}
                                    type="button"
                                    aria-pressed={active}
                                    onClick={() => setParamsById((prev) => ({ ...prev, local: { remotePort: p.remotePort, localPort: p.localPort } }))}
                                    className={cn(
                                        "rounded-full border px-2 py-0.5 text-[0.75rem] transition-colors",
                                        active ? "border-primary/50 bg-primary/10 text-primary" : "border-border bg-background text-muted-foreground hover:border-primary/30 hover:text-foreground"
                                    )}
                                >
                                    {p.label}
                                </button>
                            );
                        })}
                    </div>
                )}
            </div>
            <div className="space-y-2">
                <CommandExplainer key={`${recipe}:${mode}`} segments={segments} lit={litSegments} onActive={setActiveSeg} />
                <TaskRun command={segmentsToString(segments)} output={taskOutput(recipe, resolved, target, mode, options)} />
                {otherSegments ? (
                    <div className="grid gap-1.5 pt-1">
                        <span className="text-xs text-muted-foreground">{t(telepyWay ? "sheet.compare.ssh" : "sheet.compare.telepy")}</span>
                        <InlineCommand segments={otherSegments} />
                    </div>
                ) : (
                    <p className="flex flex-wrap items-center gap-x-3 gap-y-1 pt-1 text-xs text-muted-foreground">
                        <span>{t("sheet.compare.telepyOnly")}</span>
                        {!telepyWay && <button type="button" onClick={() => actions.setMode("telepy")} className="text-primary underline underline-offset-2">{t("sheet.compare.useTelepy")}</button>}
                    </p>
                )}
                <div className="space-y-2 pt-1 text-sm text-muted-foreground">
                    {next && (
                        <div className="flex gap-2">
                            <ArrowRight size={16} className="mt-0.5 shrink-0 text-primary" aria-hidden />
                            <div className="min-w-0 flex-1 space-y-2">{next}</div>
                        </div>
                    )}
                    {def.forwarding && (
                        !telepyWay && options.background && spec ? (
                            <div className="space-y-1.5 pl-6">
                                <p className="text-xs">{t("sheet.next.background")}</p>
                                <MiniCommand command={`pkill -f 'ssh.*${spec}'`} />
                            </div>
                        ) : (
                            <p className="pl-6 text-xs">{t("sheet.next.keepOpen")}</p>
                        )
                    )}
                </div>
            </div>
            {cardFooter}
        </section>
    );

    return (
        <div className="space-y-4 animate-fade-in-up">
            <PageHeader
                icon={<SquareTerminal />}
                title={t("sheet.title")}
                description={t("sheet.subtitle")}
                actions={
                    <>
                        <Button variant="outline" onClick={() => openWays("ways")}>
                            <Scale size={16} /> {t("sheet.ways.button")}
                        </Button>
                    </>
                }
            />

            {topBar}

            {/* 左邊：搜尋 + 清單（一起黏在畫面上，清單自己捲）；右邊：搜尋結果，或那一件事的卡片。
                Left: the search and the tree (stuck to the screen together, the tree scrolling by itself); right: the results, or that item's card. */}
            <div className="@container">
                <div className="grid items-start gap-3 @[52rem]:grid-cols-[18rem_minmax(0,1fr)] @[52rem]:gap-4">
                    <div ref={railColumn} className="min-w-0 space-y-3 @[52rem]:sticky @[52rem]:top-20 @[52rem]:flex @[52rem]:max-h-[calc(100dvh-6.5rem)] @[52rem]:flex-col">
                        <SheetSearchBox value={query} onChange={setQuery} />
                        <SheetRail tree={TREE} current={current} guide={guide} guides={guides} cliReady={setupLoading ? null : checklist.cliReady} sshWay={!telepyWay} onPick={pick} onGuide={openGuide} className="hidden @[52rem]:flex @[52rem]:min-h-0 @[52rem]:flex-1" />
                    </div>
                    {searching ? (
                        <SheetResults query={query} way={wayFilter} onWay={setWayFilter} context={cliContext} onPick={pickEntry} taskCommand={(id) => segmentsToString(buildSegments(id, paramsById[id], target, options))} onBack={leaveSearch} />
                    ) : guide !== null ? (
                        <div className="min-w-0 space-y-3">
                            <SheetPicker tree={TREE} current={current} sshWay={!telepyWay} guide={guide} guides={guides} onPick={pick} onGuide={openGuide} className="@[52rem]:hidden" />
                            <CliGuide guide={guide} onExamples={() => browse("everyday")} />
                        </div>
                    ) : (
                        <div className="min-w-0 space-y-3">
                            <SheetPicker tree={TREE} current={current} sshWay={!telepyWay} guide={null} guides={guides} onPick={pick} onGuide={openGuide} className="@[52rem]:hidden" />
                            {needsCli && (
                                <Callout tone="info" className="[&_p]:leading-relaxed">
                                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                                        <span className="min-w-0 flex-[1_1_14rem]">{t("sheet.guide.needsCli")}</span>
                                        <Button variant="outline" size="sm" onClick={() => openGuide("install")}>
                                            <Download size={15} /> {t("sheet.guide.installButton")}
                                        </Button>
                                    </span>
                                </Callout>
                            )}
                            {current.kind === "task" ? commandCard : current.entry ? <ExampleCard key={current.id} entry={current.entry} context={cliContext} footer={cardFooter} /> : <CiActionsCard context={cliContext} footer={cardFooter} />}
                            {current.kind === "task" && scene && (
                                <Disclosure icon={Route} title={t("sheet.more.scene")}>
                                    <TunnelScene nodes={scene.nodes} links={scene.links} file={scene.file} caption={caption} />
                                </Disclosure>
                            )}
                            {/* 範例：這類指令走哪條路（功能的一句話 + 路線圖）。/ An example: where such commands go (the feature's sentence and its route map). */}
                            {current.kind !== "task" && (
                                <Disclosure icon={Route} title={t("sheet.more.path")}>
                                    <div className="space-y-3">
                                        <p className="text-sm leading-relaxed text-muted-foreground"><FlagText text={t(topicWhat(current.topic))} /></p>
                                        <TopicPath topic={current.topic} />
                                        {topicIntro(current.topic) && <p className="text-sm leading-relaxed text-muted-foreground"><FlagText text={t(topicIntro(current.topic)!)} /></p>}
                                    </div>
                                </Disclosure>
                            )}
                            {/* telepy 自己處理這些（等到接通、保持連線）；ssh 的跑法才有。/ telepy handles these itself; only the ssh ways have them. */}
                            {current.kind === "task" && def.forwarding && !telepyWay && (
                                <Disclosure icon={SlidersHorizontal} title={t("sheet.more.options")}>
                                    <div className="flex flex-col">
                                        <Switch size="sm" checked={options.background} onCheckedChange={(v) => setOptions((o) => ({ ...o, background: v }))}>{t("sheet.opt.background")}</Switch>
                                        <Switch size="sm" checked={options.keepAlive} onCheckedChange={(v) => setOptions((o) => ({ ...o, keepAlive: v }))}>{t("sheet.opt.keepAlive")}</Switch>
                                        <Switch size="sm" checked={options.exitOnFailure} onCheckedChange={(v) => setOptions((o) => ({ ...o, exitOnFailure: v }))}>{t("sheet.opt.exitOnFailure")}</Switch>
                                    </div>
                                </Disclosure>
                            )}
                            <div className="flex flex-wrap gap-x-1 gap-y-1">
                                {current.kind === "task" && (
                                    <Button variant="ghost" size="sm" onClick={() => setDialog("all")}>
                                        <ListTree size={15} /> {t("sheet.allCommands")}
                                    </Button>
                                )}
                                <Button variant="ghost" size="sm" onClick={() => setDialog("tips")}>
                                    <Lightbulb size={15} /> {t("sheet.more.tips")}
                                </Button>
                                {family && (
                                    <Button variant="ghost" size="sm" onClick={() => openWays(family)}>
                                        <Scale size={15} /> {t("sheet.overlap.button")}
                                    </Button>
                                )}
                            </div>
                        </div>
                    )}
                </div>
            </div>

            <Modal isOpen={dialog === "setup"} onClose={() => setDialog(null)} size="4xl" icon={<Settings2 />} title={t("sheet.ready.title")} description={t("sheet.setup.subtitle")}>
                <div className="space-y-4">
                    <ReadinessPath
                        checklist={checklist}
                        alias={alias}
                        username={account}
                        online={online}
                        mode={mode}
                        onOpen={(id) => setOpenRequest((r) => ({ id, n: (r?.n ?? 0) + 1 }))}
                    />
                    <SetupGuide
                        openRequest={openRequest}
                        tunnelId={selected?.id ?? 0}
                        alias={alias}
                        username={account}
                        online={online}
                        mode={mode}
                        setMode={actions.setMode}
                        configText={config?.config ?? null}
                        configAliases={config ? [config.server.alias, ...(config.hosts ?? []).map((h) => h.alias)] : undefined}
                        serverAlias={config?.server.alias ?? null}
                        knownHosts={config?.known_hosts ?? null}
                        legacyAlias={config?.server.legacy_alias ?? null}
                        carrierUrl={config?.carrier_url ?? null}
                        hosts={config?.hosts}
                        serverHost={config?.server.host ?? null}
                        aliasPrefix={config ? { value: config.alias_prefix ?? "", onSave: actions.savePrefix } : undefined}
                        checklist={checklist}
                    />
                </div>
            </Modal>
            <Modal isOpen={dialog === "all"} onClose={() => setDialog(null)} size="3xl" icon={<ListTree />} title={t("sheet.more.all", { name: alias })} description={t("sheet.allHint")}>
                <div className="space-y-3">
                    {refRows.map((row) => (
                        <div key={row.label} className="grid gap-1.5">
                            <span className="text-xs font-medium text-foreground">{row.label}</span>
                            <InlineCommand segments={row.segments} />
                        </div>
                    ))}
                </div>
            </Modal>
            <WaysDialog isOpen={dialog === "ways"} onClose={() => setDialog(null)} tab={waysTab} onTab={setWaysTab} entries={SHEET_CATALOGUE} onTask={pickTask} onTopic={browse} />
            <Modal isOpen={dialog === "directions"} onClose={() => setDialog(null)} size="3xl" icon={<Info />} title={t("fwdKinds.title")} description={t("sheet.group.whichHint")}>
                <ForwardKinds active={def.direction ?? null} values={forwardValues} titled={false} />
            </Modal>
            <Modal isOpen={dialog === "tips"} onClose={() => setDialog(null)} size="xl" icon={<Lightbulb />} title={t("sheet.more.tips")}>
                <ul className="space-y-3 text-sm leading-relaxed text-muted-foreground">
                    {TIPS.map((k) => (
                        <li key={k} className="flex gap-2.5">
                            <span className="mt-2 size-1.5 shrink-0 rounded-full bg-primary/60" aria-hidden />
                            <span>{t(k)}</span>
                        </li>
                    ))}
                </ul>
            </Modal>
        </div>
    );
}

export default function CheatsheetPage() {
    return (
        <Suspense fallback={null}>
            <CheatsheetInner />
        </Suspense>
    );
}
