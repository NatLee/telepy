"use client";

/**
 * 遠端桌面頁（`/tunnels/desktop?tunnel=<id>[&lanHost=<id>]`）：在瀏覽器裡看、操作裝置（或它區網裡主機）的
 * RDP / VNC 桌面。沒連線時是表單（含畫質預設）；連上後是畫面 + 工具列：延遲 / 串流狀態（點開看每一段）、
 * 螢幕選單（VNC：偵測到的螢幕、等分切法、自己框選的區域）、鍵盤選單（送出文字 —— IME 的備援、Ctrl+Alt+Del、
 * Ctrl 當 ⌘）、貼上、全螢幕、說明、中斷。觸控裝置多兩顆：鍵盤（叫出原生鍵盤，上方有一排補充鍵）與指標 / 觸控模式
 * （和遠端瀏覽器同一個選擇）；手機上一連上就佔滿視窗（頁面裡畫面只剩一小塊），貼上 / 說明 / 回到頁面收進「更多」。「怎麼運作」（info）打開即時路徑圖，顯示現在在哪一段、卡在哪一段。
 * RustDesk 模式預設在瀏覽器裡連（RustDeskViewer：vendored 的 RustDesk 核心 + Telepy 的中繼；螢幕選單列對方回報的螢幕、
 * 畫質走 RustDesk 自己的設定），另可展開「用 RustDesk app」：從裝置探測 Direct IP 埠，給 `ssh -L` 指令。
 * Remote desktop page: a form while idle, the screen plus a toolbar once connected (latency / stream button,
 * screen menu with detected screens / even splits / a drag-selected area, keyboard menu); RustDesk connects in the
 * browser by default (RustDeskViewer), with the native-app path (port probe + ssh -L) behind a disclosure.
 */
import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import { CheckCircle2, ChevronDown, ClipboardPaste, Crop, ExternalLink, FolderOpen, Hand, Info, KeyRound, Keyboard, Loader2, Maximize2, Minimize2, Monitor, MonitorX, MoreHorizontal, MousePointer2, Plus, RefreshCw, Route, ScreenShare, Settings2, Shrink, TextCursorInput, X, XCircle } from "lucide-react";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { TOUCH_MODE_KEY, type TouchMode } from "@/lib/touchpad";
import { Switch } from "@/components/ui/switch";
import { CoverHost } from "@/components/desktop/CoverHost";
import { RustDeskFiles } from "@/components/desktop/RustDeskFiles";
import { hasAudioDecoder, streamRows } from "@/lib/desktopStreams";
import { EMPTY_SNAPSHOT, isMacPlatform, soundReport, type SoundSnapshot } from "@/lib/desktopSound";
import { SoundButton } from "@/components/desktop/SoundButton";
import { IDLE_ACTIVITY, type FileActivity } from "@/lib/rustdeskFileOps";
import { PageHeader } from "@/components/layout/PageHeader";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { SelectBox } from "@/components/ui/select-box";
import { Segmented } from "@/components/ui/segmented";
import { Chip } from "@/components/ui/section";
import { Modal } from "@/components/ui/Modal";
import { Textarea } from "@/components/ui/textarea";
import { CopyButton } from "@/components/ui/CopyButton";
import { useToast } from "@/components/ui/Toast";
import {
    DropdownMenu,
    DropdownMenuCheckboxItem,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuRadioGroup,
    DropdownMenuRadioItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { StatusDot } from "@/components/tunnels/TunnelStatus";
import { DesktopViewer, loadGuacamole, type DesktopViewerHandle } from "@/components/desktop/DesktopViewer";
import { RustDeskViewer, type RustDeskQuality, type RustDeskViewerHandle } from "@/components/desktop/RustDeskViewer";
import { loadRustDeskCore } from "@/lib/rustdesk";
import { DesktopInfoDialog } from "@/components/desktop/DesktopInfoDialog";
import { DesktopPathPicker } from "@/components/desktop/DesktopPathPicker";
import { ConnectionWaysDialog } from "@/components/desktop/ConnectionWays";
import { wayFor } from "@/lib/connectionWays";
import { RustDeskSetup } from "@/components/desktop/RustDeskSetup";
import { setupStatus, tunnelProblem } from "@/lib/rustdeskSetup";
import { DesktopStatsButton } from "@/components/desktop/DesktopStats";
import { DisplayMenu, type ChainView } from "@/components/desktop/DisplayMenu";
import { EMPTY_ZOOM, type ZoomInfo } from "@/hooks/useDesktopZoom";
import { followsWindow, requestedSize, sizeLabel } from "@/lib/desktopDisplay";
import { ConnectionBar, viewNoteKey } from "@/components/remote/ConnectionBar";
import { measureScreen } from "@/components/remote/ResolutionChain";
import { useImmersive } from "@/hooks/useImmersive";
import { SCALE_LABEL } from "@/components/desktop/DisplaySettings";
import { openPreferences } from "@/components/layout/UserPreferencesModal";
import type { FlowContext } from "@/components/desktop/DesktopFlow";
import { CommandBar } from "@/components/cheatsheet/CommandView";
import { useDesktopPage } from "@/hooks/useDesktopPage";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { CLIPBOARD_LABEL, CLIPBOARD_VALUES, clipboardAllowed, formatElapsed, isValidPort, isWslKernel, QUALITY_HINT, QUALITY_LABEL, QUALITY_VALUES, RUSTDESK_PORT, soundAvailable, type ClipboardPolicy, type DesktopMode, type DesktopPhase, type DesktopQuality } from "@/lib/desktop";
import { screenChoices, splitChoices, type ScreenChoice } from "@/lib/desktopScreens";
import { buildSegments } from "@/lib/forwardRecipes";
import { hostName } from "@/lib/lanConnect";
import type { TranslationKey } from "@/locales/en";

const CARD = "rounded-xl border border-border bg-card shadow-card";
/**
 * 工具列：手機上第一行是目標（名稱最多兩行）+「中斷連線」，第二行是只剩圖示的按鈕；寬螢幕照原本一路排下去。
 * The toolbar: on phones the first row holds the target (name up to two lines) and Disconnect, the second the
 * icon-only buttons; wider screens flow as before. 協定 chip 手機上不顯示（說明和延遲面板都有）。/ The protocol chip is
 * hidden on phones (the info dialog and the stats panel name it).
 */
const TOOLBAR = "flex flex-wrap items-center gap-x-1 gap-y-2 border-b border-border bg-card px-3 py-2 @3xl:flex-nowrap @3xl:gap-2";
/* 卡片夠寬（48rem，看的是卡片不是視窗：側欄旁、字級放大時卡片比視窗窄得多）工具列才一行：目標名稱讓位（截斷），按鈕不換行。
 * 不夠寬就維持兩行，不然後面的按鈕（中斷連線）會被擠出卡片外。
 * One row only when the card is wide enough (48rem — the card, not the window: beside the sidebar and at a large
 * display size the card is much narrower): the target name gives way (truncates) and buttons never wrap. Narrower
 * cards keep two rows, or the last buttons (Disconnect) would leave the card. */
/** 全螢幕的連線列：一律可以換行、置中（字級放大時一行放不下，連線列又不能比螢幕寬）。
 * The connection bar in full screen: always free to wrap, centred (at a large display size one row doesn't fit, and the bar can't be wider than the screen). */
const TOOLBAR_FULL = "flex flex-wrap items-center justify-center gap-x-1 gap-y-2 border-b border-border px-3 py-2 sm:gap-2";
/** 連線時間：預留到「59:59」的寬度（5 個字 + chip 的左右邊距），9s → 10s → 1:00 不會一路把旁邊的東西往右推。
 * The elapsed time keeps room for "59:59" (five characters plus the chip's padding), so 9s → 10s → 1:00 never pushes its neighbours. */
const ELAPSED = "shrink-0 min-w-[calc(5ch+0.75rem)] justify-center";
const TOOLBAR_TARGET = "flex min-w-0 basis-full items-center gap-2 @3xl:flex-initial @3xl:basis-auto";
const TARGET_LABEL = "line-clamp-2 min-w-0 text-sm text-foreground [overflow-wrap:anywhere] @3xl:truncate";
const TOOL = "max-sm:has-[>svg]:px-1.5";
/** 手機上收進「更多」選單的按鈕。/ Buttons that move into the "More" menu on phones. */
const TOOL_WIDE = `${TOOL} max-sm:hidden`;
/** 工具列按鈕的文字：側欄旁 1440 寬時放不下一行（會把「中斷連線」擠到第二行、畫面框被往下推），寬螢幕才顯示。
 * Toolbar button labels: at 1440 px beside the sidebar they no longer fit one row, so only wide screens show them. */
const TOOL_LABEL = "hidden min-[96rem]:inline";
/**
 * 畫面框：RDP 的解析度跟著框走，所以照舊佔滿高度；VNC / RustDesk 的解析度固定，手機上框改成畫面的比例
 * （不再是高高的黑框中間一張小圖），最高不超過原本的高度。
 * The screen frame: RDP sizes the remote desktop to the frame, so it keeps the full height; VNC / RustDesk have a
 * fixed resolution, so on phones the frame takes the picture's shape instead of a tall black box around a small picture.
 */
/*
 * 高度 = 視窗 − 黏著的頁首（4rem）− 工具列 − 一點邊距：連線時卡片捲到頁首下方（scroll-mt），畫面框剛好佔滿看得到的高度
 * （以前是 100dvh − 15rem 又不捲，標題和說明佔掉上面、框的下緣還在視窗外）。
 * （手機上工具列兩行，多扣 2.5rem。）Height = viewport − the sticky header (4rem) − the toolbar (two rows on phones, 2.5rem more) − a margin: on connect the card scrolls up under the
 * header, so the frame fills the visible height (it used to be 100dvh − 15rem without scrolling, and its bottom
 * edge sat below the window).
 */
const SCREEN_TALL = "h-[calc(100dvh-11rem)] min-h-80 @3xl:h-[calc(100dvh-8.5rem)]";
/** 「佔滿瀏覽器視窗」與全螢幕：整個視窗，蓋住側欄與頁首（全螢幕是把整頁送進全螢幕，這一塊再蓋滿它，見 useImmersive）。
 * "Fill the browser window" and full screen: the whole viewport over the app chrome (full screen sends the whole page
 * to full screen and this block covers it, see useImmersive). */
const FILLED = "fixed inset-0 z-40 bg-black";
const SCREEN_FITTED = `${SCREEN_TALL} max-sm:aspect-(--screen-ratio) max-sm:h-auto max-sm:max-h-[calc(100dvh-11rem)] max-sm:min-h-0`;
const screenRatio = (size: { width: number; height: number } | null) =>
    ({ "--screen-ratio": size && size.width > 0 && size.height > 0 ? `${size.width} / ${size.height}` : "16 / 10" }) as React.CSSProperties;

const PRESET_KEY: Record<NonNullable<ScreenChoice["preset"]>, TranslationKey> = {
    left: "desktop.screen.preset.left",
    right: "desktop.screen.preset.right",
    top: "desktop.screen.preset.top",
    bottom: "desktop.screen.preset.bottom",
    third1: "desktop.screen.preset.third1",
    third2: "desktop.screen.preset.third2",
    third3: "desktop.screen.preset.third3",
};

const MODE_LABEL: Record<DesktopMode, string> = { rdp: "RDP", vnc: "VNC", rustdesk: "RustDesk" };

/** Telepy 的畫質預設 → RustDesk 自己的畫質檔。/ Telepy's quality presets as RustDesk's own profiles. */
const RD_QUALITY: Record<DesktopQuality, RustDeskQuality> = { auto: "balanced", speed: "low", sharp: "best" };

export default function DesktopPage() {
    // useSearchParams 需要 Suspense 邊界。/ useSearchParams needs a Suspense boundary.
    return (
        <Suspense fallback={null}>
            <DesktopPageInner />
        </Suspense>
    );
}

function DesktopPageInner() {
    const { t } = useI18n();
    const { showSuccess } = useToast();
    const { state, actions } = useDesktopPage();
    const { tunnels, loading, tunnel, host, form, phase, failure, session, connectedAt, endedNormally, address, stats, unstable, framebuffer, scale, screens, viewportId, customArea, selecting, ctrlAsCmd, pixelRatio, isRustDesk, probeState, rdSession, rdInfo, rdPassword, quality } = state;
    const viewerRef = useRef<DesktopViewerHandle | null>(null);
    const rdViewerRef = useRef<RustDeskViewerHandle | null>(null);
    const wrapRef = useRef<HTMLDivElement | null>(null);
    const [infoOpen, setInfoOpen] = useState(false);
    // 「比較連線方式」：RDP / VNC、RustDesk 經隧道、RustDesk 伺服器三條路的差別。/ The ways-to-connect comparison.
    const [waysOpen, setWaysOpen] = useState(false);
    const [pasteOpen, setPasteOpen] = useState(false);
    const [pasteText, setPasteText] = useState("");
    const [typeOpen, setTypeOpen] = useState(false);
    const [typeText, setTypeText] = useState("");
    // 遠端複製的文字，綁在當時的 session 上（換 session 就不顯示）。/ Remote clipboard text, tied to its session.
    const [remoteClipState, setRemoteClipState] = useState<{ sid: string; text: string } | null>(null);
    const liveId = session?.session_id ?? rdSession?.session_id ?? null;
    const remoteClip = remoteClipState && liveId !== null && remoteClipState.sid === liveId ? remoteClipState.text : null;
    // 版面：頁面裡 / 佔滿瀏覽器視窗（蓋住側欄與頁首，工具列還在）/ 全螢幕（工具列收成頂端的連線列，畫面框 = 整個螢幕）。
    // The layout: in the page, filling the browser window (toolbar stays), or full screen (the toolbar becomes the
    // connection bar at the top edge, so the picture frame is the whole screen).
    const view = useImmersive(liveId !== null);
    const frameBoxRef = useRef<HTMLDivElement | null>(null);
    // 觸控裝置：鍵盤鈕（點畫面不會叫出鍵盤）、指標 / 觸控模式（和遠端瀏覽器同一個選擇，留在這台裝置上）。
    // Touch devices: the keyboard button (a tap on the picture brings up no keyboard) and pointer / touch mode
    // (the remote browser's choice, kept on this device).
    const coarse = useMediaQuery("(pointer: coarse)") === true;
    // 手機：窄（直放）或矮（橫放）。/ A phone: narrow (upright) or short (on its side).
    const phone = useMediaQuery("(pointer: coarse) and (max-width: 639.98px), (pointer: coarse) and (max-height: 499.98px)") === true;
    const [touchMode, setTouchMode] = useStoredChoice<TouchMode>(TOUCH_MODE_KEY, ["pointer", "touch"], "pointer");
    const [hintSeen, setHintSeen] = useStoredChoice<"0" | "1">("telepy.desktopPointerHintSeen", ["0", "1"], "0");
    const [kbShown, setKbShown] = useState(false);
    // 手機：頁面裡的畫面框只剩一小塊（上面是標題與說明），所以一連上就佔滿視窗；「更多」裡可以回到頁面。
    // Phones: in the page the frame is a small strip under the title, so a new session fills the window; "More" has the way back.
    const setFill = view.setFill;
    useEffect(() => {
        if (liveId !== null && phone) setFill(true);
    }, [liveId, phone, setFill]);
    // 縮放狀態（viewer 回報，工具列顯示百分比）。/ The zoom the viewer reports, for the toolbar.
    const [zoomInfo, setZoomInfo] = useState<ZoomInfo>(EMPTY_ZOOM);
    // 聲音：RDP 的靜音（只在這一頁，串流照收）與「正在播」；RustDesk 直接切 disable-audio。檔案面板：RustDesk 才有。
    // Sound: RDP's local mute and "playing" indicator; RustDesk switches disable-audio itself. Files panel: RustDesk only.
    const [mutedState, setMuted] = useState<{ sid: string; muted: boolean } | null>(null);
    // viewer 回報的聲音狀況，綁在當時的 session 上。/ The viewer's sound snapshot, tied to its session.
    const [soundSnap, setSoundSnap] = useState<{ sid: string; snap: SoundSnapshot } | null>(null);
    const [filesFor, setFilesFor] = useState<string | null>(null);
    const [filesOpenNow, setFilesOpenNow] = useState(false);
    // 「檔案」面板裡各種動作的狀態（資料流圖用）。/ The Files panel's actions, for the streams diagram.
    const [fileActivity, setFileActivity] = useState<FileActivity>(IDLE_ACTIVITY);
    const [now, setNow] = useState(() => Date.now());
    // 偵測到的螢幕配置。重算的時機：螢幕清單或畫面大小變了、選單打開時、偵測完兩秒後
    // （macOS 的排列靠畫面裡的黑色區域判斷，要等畫面畫出來）。計算讀 canvas，所以在事件 / 計時器裡做，不在 render 裡。
    // The detected screens. Recomputed when the list or framebuffer changes, when the menu opens and two seconds
    // after detection (the black-area sampling needs a painted frame); it reads the canvas, so never during render.
    const [choices, setChoices] = useState<ScreenChoice[]>([]);
    const protocol = session?.protocol ?? null;
    const recomputeChoices = useCallback(() => {
        if (!framebuffer || protocol !== "vnc") {
            setChoices([]);
            return;
        }
        setChoices(screenChoices(screens.list, framebuffer, (x, y) => viewerRef.current?.isBlack(x, y) ?? false));
    }, [framebuffer, protocol, screens.list]);

    useEffect(() => {
        if (phase !== "connected") return;
        const id = setInterval(() => setNow(Date.now()), 1000);
        return () => clearInterval(id);
    }, [phase]);
    // 開始連線、離開「佔滿視窗」：卡片捲到頁首下方，畫面框佔滿看得到的高度（佔滿時頁面變短、捲動位置會歸零）。
    // On connect and after leaving "fill the window", scroll the card up under the header (filling resets the page scroll).
    useEffect(() => {
        if (liveId && !view.covering) wrapRef.current?.scrollIntoView({ block: "start" });
    }, [liveId, view.covering]);
    useEffect(() => {
        const soon = setTimeout(recomputeChoices, 0);
        const painted = setTimeout(recomputeChoices, 2000);
        return () => {
            clearTimeout(soon);
            clearTimeout(painted);
        };
    }, [recomputeChoices]);

    const splits = useMemo(() => (framebuffer && protocol === "vnc" ? splitChoices(framebuffer) : []), [framebuffer, protocol]);
    const chosen: ScreenChoice | null = viewportId === "custom"
        ? (customArea ? { id: "custom", name: t("desktop.screen.custom"), viewport: customArea } : null)
        : [...choices, ...splits].find((c) => c.id === viewportId) ?? null;
    const viewport = chosen?.viewport ?? null;
    const choiceLabel = (c: ScreenChoice) => (c.preset ? t(PRESET_KEY[c.preset]) : c.name);

    // 連線中 = 那個 session 實際用的方向；還沒連 = 下一次會拿到的（個人選擇套上站台上限）。
    // While connected, the session's own direction; before that, what the next session will get.
    const clipboard = session?.clipboard ?? rdSession?.clipboard ?? state.clipboard.effective;
    const clipboardLimited = !clipboardAllowed(state.clipboard.choice, session?.clipboard_limit ?? rdSession?.clipboard_limit ?? state.clipboard.limit);
    const muted = !!session && mutedState?.sid === session.session_id && mutedState.muted;
    const filesOpen = !!rdSession && filesFor === rdSession.session_id;
    const decoder = typeof window !== "undefined" && hasAudioDecoder(window as unknown as Record<string, unknown>);
    // 連線中 = 那個 session 的聲音；還沒連 = 下一次會怎樣。/ Sound of this session, or of the next one.
    const soundOn = session ? !!session.audio : state.audio;
    // 連線中的聲音卡在哪（工具列按鈕與資訊對話框的聲音那一條）。/ Where a connected session's sound stops.
    const sound = phase === "connected" && liveId !== null && connectedAt !== null
        ? soundReport({
            mode: session ? session.protocol : "rustdesk",
            wanted: soundOn,
            muted,
            decoder,
            connectedMs: Math.max(0, now - connectedAt),
            snapshot: soundSnap?.sid === liveId ? soundSnap.snap : EMPTY_SNAPSHOT,
            peerPlatform: rdInfo?.platform ?? null,
        })
        : null;
    const onSound = (snap: SoundSnapshot) => {
        if (liveId !== null) setSoundSnap({ sid: liveId, snap });
    };
    const fileTransfer = rdSession ? rdSession.file_transfer !== false : true;
    // RustDesk 用 app 的路（探測過、瀏覽器裡沒在連）：階段跟著探測；其餘都是瀏覽器 session 的階段。
    // The native-app path (probed, nothing connecting in the browser) follows the probe; everything else the session.
    const rdNative = isRustDesk && phase === "idle" && !rdSession && probeState.state !== "idle";
    const flowPhase: DesktopPhase = rdNative
        ? (probeState.state === "checking" ? "starting" : probeState.state === "ok" ? "connected" : "failed")
        : phase;
    const flowFailure = rdNative ? probeState.failure : failure;
    const ctx: FlowContext = useMemo(() => ({
        phase: flowPhase,
        failure: flowFailure,
        inBrowser: !rdNative,
        protocol: form.protocol,
        port: isValidPort(form.port) ? Number(form.port) : 0,
        deviceName: tunnel?.name ?? t("desktop.flow.device"),
        account: form.account,
        lanHost: host ? { name: hostName(host), address: host.address } : null,
        clipboard,
        clipboardLimited,
        savedLogin: !!state.savedLogin,
        stats,
        streams: streamRows({ mode: form.protocol, clipboard, clipboardLimit: session?.clipboard_limit ?? rdSession?.clipboard_limit ?? state.clipboard.limit, sound: soundOn, muted, soundDecoder: decoder, soundLive: sound, fileTransfer, filesOpen: filesOpen && filesOpenNow, fileActivity }),
    }), [flowPhase, flowFailure, rdNative, form.protocol, form.port, form.account, tunnel, host, clipboard, clipboardLimited, t, state.savedLogin, stats, session, rdSession, state.clipboard.limit, soundOn, muted, decoder, sound, fileTransfer, filesOpen, filesOpenNow, fileActivity]);

    const targetLabel = host ? `${hostName(host)} · ${address}` : t("desktop.targetDeviceShort", { address });
    const noteKey = viewNoteKey(view.kind, view.keysLocked);
    const barNote = noteKey ? t(noteKey) : null;
    // ⌘（Mac）或 Win：補充鍵列上那顆鍵的字。/ ⌘ for a Mac, Win otherwise: the label on the extra keys row.
    const metaLabel = (session ? screens.os === "Darwin" : isMacPlatform(rdInfo?.platform ?? "")) ? "⌘" : "Win";
    // 解析度鏈（顯示選單打開時量）：跟著框走的 session（RDP、要求改大小的 VNC）與固定大小的 RDP 有「向遠端要的」，
    // 其餘（一般 VNC、RustDesk）由遠端決定。和 viewer 實際送出的是同一個算式（requestedSize）。
    // The resolution chain, measured when the Display menu opens: a session that follows the frame, or an RDP session
    // with a fixed size, has an "asked for"; a plain VNC or RustDesk remote decides. Same formula as the viewer sends.
    const display = state.display;
    const full = view.full;
    const rdSize = rdSession ? (rdInfo?.displays[rdInfo.currentDisplay] ?? null) : null;
    const resolution = useCallback((): ChainView | null => {
        const facts = measureScreen(frameBoxRef.current);
        const common = { screen: facts.screen, ratio: facts.ratio, frame: facts.frame, full };
        if (!session) {
            return { input: { ...common, asked: null, wanted: null, remote: rdSize ? { width: rdSize.width, height: rdSize.height } : null, hidpi: null }, at: facts.at, max: null };
        }
        const max = session.max_resolution ?? null;
        const fixed = session.protocol === "rdp" && !session.resize;
        const asks = (!!session.resize || fixed) && !!facts.frame;
        const wanted = asks ? requestedSize(display, session.protocol, facts.frame!, pixelRatio, null) : null;
        const asked = asks ? requestedSize(display, session.protocol, facts.frame!, pixelRatio, max) : null;
        return { input: { ...common, asked, wanted, remote: framebuffer, fixed, couldAsk: session.protocol === "vnc" && !session.resize, hidpi: session.resize ? display.hidpi : null }, at: facts.at, max };
    }, [session, rdSize, framebuffer, display, pixelRatio, full]);
    // 「解析度跟著視窗」（顯示選單）：RDP 是帳號上的解析度選擇，一開始就跟著視窗的 session 連線中就能切（改成固定 = 送一次
    // 固定的大小）；一開始就固定的 session（中繼不收 size）和 VNC（連線時就決定要不要請遠端改）要下次連線才生效；RustDesk 做不到。
    // "Resolution follows the window" (Display menu): for RDP it is the account's resolution choice, live in a session
    // that started following (switching to fixed sends the fixed size once); a session that started fixed (the relay
    // drops `size`) and VNC (decided at connect) take it from the next connection; RustDesk cannot.
    const followSwitch = (() => {
        if (!session) return { checked: false, note: t("remoteView.follow.rustdesk") };
        const checked = followsWindow(display, session.protocol);
        const live = session.protocol === "rdp" && !!session.resize;
        const pending = !live && checked !== !!session.resize;
        // 一切照常（跟著視窗、或 VNC 沒開）就不多說；要說的只有：下次連線才生效、固定大小在這邊縮放、VNC 只有虛擬桌面會照做。
        // Nothing to add while things are as usual (following, or VNC left off); only: takes effect next time, a fixed size is zoomed here, VNC only resizes virtual desktops.
        const note = pending ? t("remoteView.follow.next") : session.protocol === "vnc" ? (checked ? t("remoteView.follow.vnc") : null) : checked ? null : t("remoteView.follow.offHint");
        const onChange = (on: boolean) => actions.setDisplay(session.protocol === "vnc" ? { vncResize: on } : { resolution: on ? "window" : "fixed" });
        return { checked, onChange, note };
    })();
    const onRemoteClipboard = (text: string) => {
        if (liveId !== null) setRemoteClipState({ sid: liveId, text });
        void navigator.clipboard?.writeText(text).then(() => showSuccess(t("desktop.clipboardCopied"))).catch(() => undefined);
    };
    const sendPaste = () => {
        if (!pasteText) return;
        viewerRef.current?.sendClipboard(pasteText);
        setPasteOpen(false);
        setPasteText("");
        showSuccess(t("desktop.pasteSent"));
        viewerRef.current?.focus();
    };
    const sendTyped = () => {
        if (!typeText) return;
        (viewerRef.current ?? rdViewerRef.current)?.typeText(typeText);
        setTypeOpen(false);
        setTypeText("");
        showSuccess(t("desktop.typeText.sent"));
        // 對話框關掉後 Radix 會把焦點還給選單按鈕，所以晚一點再把焦點放回畫面。/ Radix returns focus to the menu trigger on close; refocus after that.
        setTimeout(() => (viewerRef.current ?? rdViewerRef.current)?.focus(), 150);
    };

    const disconnectButton = (ref: React.RefObject<{ disconnect: () => void } | null>, className: string) => (
        <Button size="sm" variant="destructive" className={className} onClick={() => { ref.current?.disconnect(); actions.stop(); }} title={t("desktop.disconnect")} aria-label={t("desktop.disconnect")}>
            <MonitorX size={15} /> <span className="hidden sm:inline">{t("desktop.disconnect")}</span>
        </Button>
    );
    const headerActions = (
        <>
            <Button variant="outline" onClick={() => setWaysOpen(true)}>
                <Route size={16} /> {t("desktop.ways.button")}
            </Button>
            <Button variant="outline" onClick={() => setInfoOpen(true)}>
                <Info size={16} /> {t("desktop.howItWorks")}
            </Button>
        </>
    );
    const currentWay = wayFor(form.protocol);
    const connected = phase === "connected";
    const pointerMode = touchMode === "pointer";
    const toggleKeyboard = () => (viewerRef.current ?? rdViewerRef.current)?.toggleKeyboard();
    // 觸控裝置的兩顆：鍵盤、指標 / 觸控。/ The two touch-device buttons: keyboard, pointer / touch.
    const touchTools = coarse && (
        <>
            <Button
                size="sm"
                variant={kbShown ? "secondary" : "ghost"}
                className={TOOL}
                disabled={!connected || selecting}
                // 按下時別把焦點搶走，鍵盤才不會先收再開。/ Keep focus where it is on press, so the keyboard doesn't close and reopen.
                onPointerDown={(e) => e.preventDefault()}
                onClick={toggleKeyboard}
                aria-pressed={kbShown}
                aria-label={t(kbShown ? "desktop.keyboard.hide" : "desktop.keyboard.show")}
                title={t(kbShown ? "desktop.keyboard.hide" : "desktop.keyboard.show")}
            >
                <Keyboard size={15} />
            </Button>
            <Button
                size="sm"
                variant="ghost"
                className={TOOL}
                disabled={!connected || selecting}
                onClick={() => setTouchMode(pointerMode ? "touch" : "pointer")}
                aria-label={t(pointerMode ? "browser.touch.pointerOn" : "browser.touch.touchOn")}
                title={t(pointerMode ? "browser.touch.pointerOn" : "browser.touch.touchOn")}
            >
                {pointerMode ? <MousePointer2 size={15} /> : <Hand size={15} />}
            </Button>
        </>
    );
    // 第一次用指標模式：一行手勢說明，看過就收。/ First time in pointer mode: one line of gestures, dismissed for good.
    const touchHint = coarse && connected && pointerMode && hintSeen === "0" && (
        <div role="status" className="flex items-start gap-2 border-b border-border bg-card px-3 py-2 text-xs text-muted-foreground">
            <MousePointer2 size={14} className="mt-0.5 shrink-0 text-primary" aria-hidden />
            <span className="min-w-0 flex-1">{t("desktop.touch.hint")}</span>
            <button type="button" onClick={() => setHintSeen("1")} aria-label={t("common.close")} className="rounded p-0.5 hover:bg-muted hover:text-foreground">
                <X size={14} />
            </button>
        </div>
    );
    // 鍵盤選單的按鈕：觸控裝置上鍵盤圖示給了鍵盤鈕，這顆改成「更多」。/ The keyboard menu's trigger: on touch devices the keyboard icon belongs to the keyboard button, so this one reads "More".
    const menuIcon = coarse ? <MoreHorizontal size={15} /> : <Keyboard size={15} />;
    const menuTitle = coarse ? t("desktop.more") : t("desktop.keyboard.menu");
    // RustDesk 的螢幕選單內容（對方回報的螢幕、畫質）：寬螢幕是自己的選單，手機上併進「更多」。
    // The RustDesk screen menu's content (the peer's displays, quality): its own menu on wide screens, part of "More" on phones.
    const rdScreenItems = (
        <>
                                <DropdownMenuLabel>{t("desktop.screen.menu")}</DropdownMenuLabel>
                                {rdInfo && rdInfo.displays.length > 1 ? (
                                    <DropdownMenuRadioGroup value={String(rdInfo.currentDisplay)} onValueChange={(v) => { rdViewerRef.current?.switchDisplay(Number(v)); rdViewerRef.current?.focus(); }}>
                                        {rdInfo.displays.map((d, i) => (
                                            <DropdownMenuRadioItem key={i} value={String(i)}>
                                                <span className="min-w-0 flex-1 truncate">{t("desktop.screen.display", { n: i + 1 })}</span>
                                                <span className="font-mono text-xs text-muted-foreground">{d.width}×{d.height}</span>
                                            </DropdownMenuRadioItem>
                                        ))}
                                    </DropdownMenuRadioGroup>
                                ) : (
                                    <p className="px-2 py-1.5 text-xs text-muted-foreground">{t("desktop.screen.single")}</p>
                                )}
                                <DropdownMenuSeparator />
                                <DropdownMenuLabel className="text-xs text-muted-foreground">{t("desktop.field.quality")}</DropdownMenuLabel>
                                <DropdownMenuRadioGroup value={quality} onValueChange={(v) => actions.setQuality(v as DesktopQuality)}>
                                    {QUALITY_VALUES.map((q) => (
                                        <DropdownMenuRadioItem key={q} value={q}>{t(QUALITY_LABEL[q])}</DropdownMenuRadioItem>
                                    ))}
                                </DropdownMenuRadioGroup>
        </>
    );
    // 手機上從工具列收進選單的項目。/ What leaves the toolbar for the menu on phones.
    const phoneItems = (paste: boolean, extra?: React.ReactNode) => (
        <div className="sm:hidden">
            <DropdownMenuSeparator />
            {extra}
            {paste && (
                <DropdownMenuItem onSelect={() => setPasteOpen(true)}>
                    <ClipboardPaste size={14} /> {t("desktop.paste")}
                </DropdownMenuItem>
            )}
            <DropdownMenuItem onSelect={() => setInfoOpen(true)}>
                <Info size={14} /> {t("desktop.howItWorks")}
            </DropdownMenuItem>
            {view.mode === "fill" && (
                <DropdownMenuItem onSelect={() => view.setFill(false)}>
                    <Shrink size={14} /> {t("desktop.display.fillExit")}
                </DropdownMenuItem>
            )}
        </div>
    );
    const isDeviceDesktop = !!session && session.target.lan_host_id === null;
    // RustDesk：畫質預設換了就告訴核心（連上時套一次）。/ RustDesk: push the quality profile to the core (once on connect too).
    useEffect(() => {
        if (rdSession && connected) rdViewerRef.current?.setQuality(RD_QUALITY[quality]);
    }, [rdSession, connected, quality]);
    const rdCurrent = rdInfo?.displays[rdInfo.currentDisplay] ?? null;
    const rdDisplay = rdCurrent ? { width: rdCurrent.width, height: rdCurrent.height } : null;

    return (
        <div className="animate-fade-in-up space-y-6">
            <PageHeader icon={<ScreenShare />} title={t("desktop.title")} description={t("desktop.description")} actions={!session && !rdSession && headerActions} />

            {session ? (
                <CoverHost covering={view.covering} slotClassName="" ref={wrapRef} className={cn("@container flex scroll-mt-[4.5rem] flex-col overflow-hidden", view.covering ? FILLED : CARD)}>
                    <ConnectionBar
                        full={view.full}
                        className={view.full ? TOOLBAR_FULL : TOOLBAR}
                        note={barNote}
                        onHidden={() => viewerRef.current?.focus()}
                        below={<>
                            {touchHint}
                            {remoteClip !== null && clipboard === "both" && (
                                <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-xs text-muted-foreground">
                                    <span className="shrink-0">{t("desktop.remoteClipboard")}</span>
                                    <span className="min-w-0 flex-1 truncate font-mono text-foreground">{remoteClip}</span>
                                    <CopyButton value={remoteClip} />
                                </div>
                            )}
                        </>}
                    >
                        <div className={TOOLBAR_TARGET}>
                            <StatusDot online={connected} />
                            <span className={TARGET_LABEL} title={targetLabel}>{targetLabel}</span>
                            <Chip mono className="hidden shrink-0 min-[96rem]:inline-flex">{MODE_LABEL[form.protocol]}</Chip>
                            {connected && connectedAt && <Chip mono className={ELAPSED}>{formatElapsed((now - connectedAt) / 1000)}</Chip>}
                            {disconnectButton(viewerRef, "ml-auto shrink-0 @3xl:hidden")}
                        </div>
                        {connected && <DesktopStatsButton stats={stats} unstable={unstable} now={now} framebuffer={framebuffer} viewport={viewport} scale={scale} />}
                        <span className="flex-1" />
                        {session.protocol === "vnc" && (
                            <DropdownMenu onOpenChange={(open) => { if (open) recomputeChoices(); }}>
                                <DropdownMenuTrigger asChild>
                                    <Button size="sm" variant="ghost" className={TOOL} disabled={!connected || selecting} title={t("desktop.screen.menu")}>
                                        <Monitor size={15} />
                                        <span className={cn(TOOL_LABEL, "max-w-32 truncate")}>{chosen ? choiceLabel(chosen) : t("desktop.screen.whole")}</span>
                                        <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                                    </Button>
                                </DropdownMenuTrigger>
                                <DropdownMenuContent align="end" className="w-64">
                                    <DropdownMenuLabel>{t("desktop.screen.menu")}</DropdownMenuLabel>
                                    <DropdownMenuRadioGroup value={chosen ? chosen.id : ""} onValueChange={(v) => { actions.setViewportId(v); viewerRef.current?.focus(); }}>
                                        <DropdownMenuRadioItem value="">
                                            <span className="flex-1">{t("desktop.screen.whole")}</span>
                                            {framebuffer && <span className="font-mono text-xs text-muted-foreground">{framebuffer.width}×{framebuffer.height}</span>}
                                        </DropdownMenuRadioItem>
                                        {choices.some((c) => c.guessed) && (
                                            <DropdownMenuLabel className="text-xs text-muted-foreground">{t("desktop.screen.guessed")}</DropdownMenuLabel>
                                        )}
                                        {choices.map((c, i) => (
                                            <DropdownMenuRadioItem key={c.id} value={c.id}>
                                                <span className="min-w-0 flex-1 truncate">{c.guessed ? `${i + 1} · ` : ""}{choiceLabel(c)}{c.primary && !c.guessed ? ` · ${t("desktop.screen.primary")}` : ""}</span>
                                                {!c.guessed && <span className="font-mono text-xs text-muted-foreground">{c.viewport.width}×{c.viewport.height}</span>}
                                            </DropdownMenuRadioItem>
                                        ))}
                                        {customArea && (
                                            <DropdownMenuRadioItem value="custom">
                                                <span className="min-w-0 flex-1 truncate">{t("desktop.screen.custom")}</span>
                                                <span className="font-mono text-xs text-muted-foreground">{customArea.width}×{customArea.height}</span>
                                            </DropdownMenuRadioItem>
                                        )}
                                        {splits.length > 0 && (
                                            <>
                                                <DropdownMenuSeparator />
                                                <DropdownMenuLabel className="text-xs text-muted-foreground">{t("desktop.screen.split")}</DropdownMenuLabel>
                                                {splits.map((c) => (
                                                    <DropdownMenuRadioItem key={c.id} value={c.id}>
                                                        <span className="min-w-0 flex-1 truncate">{choiceLabel(c)}</span>
                                                        <span className="font-mono text-xs text-muted-foreground">{c.viewport.width}×{c.viewport.height}</span>
                                                    </DropdownMenuRadioItem>
                                                ))}
                                            </>
                                        )}
                                    </DropdownMenuRadioGroup>
                                    <DropdownMenuSeparator />
                                    <DropdownMenuItem onSelect={() => actions.startSelecting()}>
                                        <Crop size={14} /> {customArea ? t("desktop.screen.adjustArea") : t("desktop.screen.selectArea")}
                                    </DropdownMenuItem>
                                    {customArea && (
                                        <DropdownMenuItem onSelect={() => actions.forgetArea()}>
                                            <XCircle size={14} /> {t("desktop.screen.forgetArea")}
                                        </DropdownMenuItem>
                                    )}
                                    {choices.length === 0 && screens.state !== "loading" && screens.state !== "changed" && (
                                        <p className="px-2 py-1.5 text-xs text-muted-foreground">{isDeviceDesktop ? t("desktop.screen.single") : t("desktop.screen.lanNote")}</p>
                                    )}
                                    {screens.state === "loading" && <p className="px-2 py-1.5 text-xs text-muted-foreground">{t("desktop.screen.detecting")}</p>}
                                    {screens.state === "failed" && <p className="px-2 py-1.5 text-xs text-destructive">{t("desktop.screen.failed")}</p>}
                                    {screens.state === "changed" && <p className="px-2 py-1.5 text-xs text-destructive">{t("desktop.screen.changed")}</p>}
                                    {isDeviceDesktop && (
                                        <>
                                            <DropdownMenuSeparator />
                                            <DropdownMenuItem disabled={screens.state === "loading"} onSelect={() => void actions.detectScreens()}>
                                                <RefreshCw size={14} /> {t("desktop.screen.detect")}
                                            </DropdownMenuItem>
                                        </>
                                    )}
                                </DropdownMenuContent>
                            </DropdownMenu>
                        )}
                        {touchTools}
                        <DisplayMenu
                            info={zoomInfo}
                            commands={() => viewerRef.current?.zoom}
                            resolution={resolution}
                            hidpi={state.display.hidpi}
                            onHidpi={(on) => actions.setDisplay({ hidpi: on })}
                            follow={followSwitch}
                            view={view}
                            disabled={!connected || selecting}
                            className={TOOL}
                        />
                        <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                                <Button size="sm" variant="ghost" className={TOOL} disabled={!connected || selecting} title={menuTitle} aria-label={menuTitle}>
                                    {menuIcon} <span className={TOOL_LABEL}>{menuTitle}</span>
                                    <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                                </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(18rem,calc(100vw-1rem))]">
                                <DropdownMenuItem onSelect={() => setTypeOpen(true)}>
                                    <TextCursorInput size={14} /> {t("desktop.keyboard.typeText")}
                                </DropdownMenuItem>
                                {session.protocol === "rdp" && (
                                    <DropdownMenuItem onSelect={() => viewerRef.current?.sendCtrlAltDel()}>
                                        <Keyboard size={14} /> Ctrl+Alt+Del
                                    </DropdownMenuItem>
                                )}
                                <DropdownMenuSeparator />
                                <DropdownMenuCheckboxItem checked={ctrlAsCmd} onCheckedChange={(on) => actions.setCtrlMode(on ? "on" : "off")}>
                                    <span className="block">
                                        {t("desktop.keyboard.ctrlAsCmd")}
                                        <span className="block text-xs text-muted-foreground">{t("desktop.keyboard.ctrlAsCmdHint")}</span>
                                    </span>
                                </DropdownMenuCheckboxItem>
                                {phoneItems(clipboard !== "off")}
                            </DropdownMenuContent>
                        </DropdownMenu>
                        {session.audio && sound && (
                            <SoundButton
                                report={sound}
                                className={TOOL}
                                action={muted ? "desktop.sound.unmute" : "desktop.sound.mute"}
                                pressed={!muted}
                                disabled={!connected}
                                onToggle={() => {
                                    if (muted) viewerRef.current?.resumeSound();
                                    setMuted({ sid: session.session_id, muted: !muted });
                                }}
                                onResume={() => viewerRef.current?.resumeSound()}
                            />
                        )}
                        {clipboard !== "off" && (
                            <Button size="sm" variant="ghost" className={TOOL_WIDE} onClick={() => setPasteOpen(true)} disabled={!connected || selecting} title={t("desktop.pasteTitle")}>
                                <ClipboardPaste size={15} /> <span className={TOOL_LABEL}>{t("desktop.paste")}</span>
                            </Button>
                        )}
                        {view.mode === "fill" && (
                            <Button size="sm" variant="secondary" className={TOOL_WIDE} onClick={() => view.setFill(false)} title={t("desktop.display.fillExit")} aria-label={t("desktop.display.fillExit")}>
                                <Shrink size={15} /> <span className={TOOL_LABEL}>{t("desktop.display.fillExit")}</span>
                            </Button>
                        )}
                        <Button size="sm" variant={view.full ? "secondary" : "ghost"} className={TOOL} onClick={view.toggleFull} title={view.full ? t("desktop.exitFullscreen") : t("desktop.fullscreen")} aria-label={view.full ? t("desktop.exitFullscreen") : t("desktop.fullscreen")}>
                            {view.full ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
                            {view.full && <span className="hidden sm:inline">{t("desktop.exitFullscreen")}</span>}
                        </Button>
                        <Button size="sm" variant="ghost" className={TOOL_WIDE} onClick={() => setInfoOpen(true)} title={t("desktop.howItWorks")} aria-label={t("desktop.howItWorks")}>
                            <Info size={15} />
                        </Button>
                        {disconnectButton(viewerRef, "@max-3xl:hidden")}
                    </ConnectionBar>
                    <div ref={frameBoxRef} className={cn("relative", view.covering ? "min-h-0 flex-1" : session.protocol === "vnc" && !session.resize ? SCREEN_FITTED : SCREEN_TALL)} style={screenRatio(viewport ?? framebuffer)}>
                        <DesktopViewer
                            ref={viewerRef}
                            start={session}
                            viewport={viewport}
                            selecting={selecting}
                            onAreaSelected={actions.finishSelecting}
                            pixelRatio={pixelRatio}
                            display={state.display}
                            onZoom={setZoomInfo}
                            ctrlAsCmd={ctrlAsCmd}
                            onConnected={actions.onConnected}
                            onEnded={actions.onEnded}
                            onRemoteClipboard={onRemoteClipboard}
                            onStats={actions.onStats}
                            onTunnelUnstable={actions.onTunnelUnstable}
                            onDisplaySize={actions.onDisplaySize}
                            onScale={actions.onScale}
                            muted={muted}
                            onSound={onSound}
                            pointerMode={pointerMode}
                            onKeyboard={setKbShown}
                            metaLabel={metaLabel}
                        />
                        {!connected && (
                            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/80 p-4 text-center text-sm text-white">
                                <span className="size-8 animate-spin rounded-full border-2 border-white/30 border-t-white" aria-hidden />
                                <span>{t("desktop.flow.now.connecting")}</span>
                                <Button size="sm" variant="secondary" onClick={() => setInfoOpen(true)}>
                                    <Info size={15} /> {t("desktop.whatsHappening")}
                                </Button>
                            </div>
                        )}
                    </div>
                </CoverHost>
            ) : rdSession ? (
                <CoverHost covering={view.covering} slotClassName="" ref={wrapRef} className={cn("@container flex scroll-mt-[4.5rem] flex-col overflow-hidden", view.covering ? FILLED : CARD)}>
                    <ConnectionBar
                        full={view.full}
                        className={view.full ? TOOLBAR_FULL : TOOLBAR}
                        note={barNote}
                        onHidden={() => rdViewerRef.current?.focus()}
                        below={<>
                            {touchHint}
                            {remoteClip !== null && (
                                <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-xs text-muted-foreground">
                                    <span className="shrink-0">{t("desktop.remoteClipboard")}</span>
                                    <span className="min-w-0 flex-1 truncate font-mono text-foreground">{remoteClip}</span>
                                    <CopyButton value={remoteClip} />
                                </div>
                            )}
                        </>}
                    >
                        <div className={TOOLBAR_TARGET}>
                            <StatusDot online={connected} />
                            <span className={TARGET_LABEL} title={targetLabel}>{targetLabel}</span>
                            <Chip mono className="hidden shrink-0 min-[96rem]:inline-flex">RustDesk</Chip>
                            {connected && connectedAt && <Chip mono className={ELAPSED}>{formatElapsed((now - connectedAt) / 1000)}</Chip>}
                            {disconnectButton(rdViewerRef, "ml-auto shrink-0 @3xl:hidden")}
                        </div>
                        {connected && <DesktopStatsButton stats={stats} unstable={unstable} now={now} framebuffer={rdDisplay} viewport={null} scale={null} engine="rustdesk" />}
                        <span className="flex-1" />
                        <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                                <Button size="sm" variant="ghost" className={TOOL_WIDE} disabled={!connected} title={t("desktop.screen.menu")}>
                                    <Monitor size={15} />
                                    <span className={cn(TOOL_LABEL, "max-w-32 truncate")}>{rdInfo && rdInfo.displays.length > 1 ? t("desktop.screen.display", { n: rdInfo.currentDisplay + 1 }) : t("desktop.screen.whole")}</span>
                                    <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                                </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end" className="w-64">
                                {rdScreenItems}
                            </DropdownMenuContent>
                        </DropdownMenu>
                        {touchTools}
                        <DisplayMenu
                            info={zoomInfo}
                            commands={() => rdViewerRef.current?.zoom}
                            resolution={resolution}
                            hidpi={null}
                            onHidpi={() => undefined}
                            follow={followSwitch}
                            view={view}
                            disabled={!connected}
                            className={TOOL}
                        />
                        <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                                <Button size="sm" variant="ghost" className={TOOL} disabled={!connected} title={menuTitle} aria-label={menuTitle}>
                                    {menuIcon} <span className={TOOL_LABEL}>{menuTitle}</span>
                                    <ChevronDown size={13} className="hidden text-muted-foreground sm:block" aria-hidden />
                                </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(18rem,calc(100vw-1rem))]">
                                <DropdownMenuItem onSelect={() => setTypeOpen(true)}>
                                    <TextCursorInput size={14} /> {t("desktop.keyboard.typeText")}
                                </DropdownMenuItem>
                                <DropdownMenuItem onSelect={() => rdViewerRef.current?.sendCtrlAltDel()}>
                                    <Keyboard size={14} /> Ctrl+Alt+Del
                                </DropdownMenuItem>
                                {phoneItems(false, <>
                                    <DropdownMenuCheckboxItem checked={filesOpen} disabled={!fileTransfer} onCheckedChange={(on) => setFilesFor(on ? rdSession.session_id : null)}>
                                        {t("desktop.files.button")}
                                    </DropdownMenuCheckboxItem>
                                    <DropdownMenuSeparator />
                                    {rdScreenItems}
                                    <DropdownMenuSeparator />
                                </>)}
                            </DropdownMenuContent>
                        </DropdownMenu>
                        {sound && (
                            <SoundButton
                                report={sound}
                                className={TOOL}
                                action={state.audio ? "desktop.sound.turnOff" : "desktop.sound.turnOn"}
                                pressed={state.audio && decoder}
                                disabled={!connected || !decoder}
                                onToggle={() => {
                                    if (!state.audio) rdViewerRef.current?.resumeSound();
                                    actions.setAudio(!state.audio);
                                }}
                                onResume={() => rdViewerRef.current?.resumeSound()}
                            />
                        )}
                        <Button size="sm" variant={filesOpen ? "secondary" : "ghost"} className={TOOL_WIDE} onClick={() => setFilesFor(filesOpen ? null : rdSession.session_id)} disabled={!connected || !fileTransfer} aria-pressed={filesOpen} title={fileTransfer ? t("desktop.files.button") : t("desktop.files.err.disabled")}>
                            <FolderOpen size={15} /> <span className={TOOL_LABEL}>{t("desktop.files.button")}</span>
                        </Button>
                        {view.mode === "fill" && (
                            <Button size="sm" variant="secondary" className={TOOL_WIDE} onClick={() => view.setFill(false)} title={t("desktop.display.fillExit")} aria-label={t("desktop.display.fillExit")}>
                                <Shrink size={15} /> <span className={TOOL_LABEL}>{t("desktop.display.fillExit")}</span>
                            </Button>
                        )}
                        <Button size="sm" variant={view.full ? "secondary" : "ghost"} className={TOOL} onClick={view.toggleFull} title={view.full ? t("desktop.exitFullscreen") : t("desktop.fullscreen")} aria-label={view.full ? t("desktop.exitFullscreen") : t("desktop.fullscreen")}>
                            {view.full ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
                            {view.full && <span className="hidden sm:inline">{t("desktop.exitFullscreen")}</span>}
                        </Button>
                        <Button size="sm" variant="ghost" className={TOOL_WIDE} onClick={() => setInfoOpen(true)} title={t("desktop.howItWorks")} aria-label={t("desktop.howItWorks")}>
                            <Info size={15} />
                        </Button>
                        {disconnectButton(rdViewerRef, "@max-3xl:hidden")}
                    </ConnectionBar>
                    <div className={cn("flex min-h-0 flex-col lg:flex-row", view.covering && "flex-1")}>
                    <div ref={frameBoxRef} className={cn("relative min-w-0 lg:flex-1", view.covering ? "min-h-0 flex-1" : SCREEN_FITTED)} style={screenRatio(rdDisplay)}>
                        <RustDeskViewer
                            audio={state.audio}
                            onSound={onSound}
                            ref={rdViewerRef}
                            start={rdSession}
                            password={rdPassword}
                            onConnected={actions.onConnected}
                            onEnded={actions.onEnded}
                            onPeerInfo={actions.onRdPeerInfo}
                            onStats={actions.onRdStats}
                            onRemoteClipboard={onRemoteClipboard}
                            display={state.display}
                            onZoom={setZoomInfo}
                            pointerMode={pointerMode}
                            onKeyboard={setKbShown}
                            metaLabel={metaLabel}
                        />
                        {!connected && (
                            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/80 p-4 text-center text-sm text-white">
                                <span className="size-8 animate-spin rounded-full border-2 border-white/30 border-t-white" aria-hidden />
                                <span>{t("desktop.flow.now.connecting")}</span>
                                <Button size="sm" variant="secondary" onClick={() => setInfoOpen(true)}>
                                    <Info size={15} /> {t("desktop.whatsHappening")}
                                </Button>
                            </div>
                        )}
                    </div>
                    {filesOpen && (
                        <div className="h-96 shrink-0 border-t border-border lg:h-auto lg:w-80 lg:border-l lg:border-t-0">
                            <RustDeskFiles parent={rdSession} password={rdPassword} onClose={() => setFilesFor(null)} onStateChange={setFilesOpenNow} onActivity={setFileActivity} deviceName={tunnel?.name} />
                        </div>
                    )}
                    </div>
                </CoverHost>
            ) : (
                <ConnectPanel state={state} actions={actions} onInfo={() => setInfoOpen(true)} onCompare={() => setWaysOpen(true)} />
            )}

            {!session && !rdSession && endedNormally && phase === "idle" && <Callout tone="info">{t("desktop.ended")}</Callout>}
            {!loading && tunnels.length === 0 && (
                <Callout tone="tip">
                    {t("desktop.noTunnels")}{" "}
                    <Link className="text-primary underline-offset-2 hover:underline" href="/tunnels/create"><Plus size={14} className="inline align-[-2px]" /> {t("desktop.addDevice")}</Link>
                </Callout>
            )}

            <DesktopInfoDialog isOpen={infoOpen} onClose={() => setInfoOpen(false)} ctx={ctx} onCompare={() => { setInfoOpen(false); setWaysOpen(true); }} />
            <ConnectionWaysDialog isOpen={waysOpen} onClose={() => setWaysOpen(false)} current={currentWay} />
            <Modal
                isOpen={pasteOpen}
                onClose={() => setPasteOpen(false)}
                title={t("desktop.pasteTitle")}
                description={t("desktop.pasteDescription")}
                icon={<ClipboardPaste />}
                size="lg"
                footer={
                    <>
                        <Button variant="outline" onClick={() => setPasteOpen(false)}>{t("common.cancel")}</Button>
                        <Button onClick={sendPaste} disabled={!pasteText}>{t("desktop.pasteSend")}</Button>
                    </>
                }
            >
                <Textarea value={pasteText} onChange={(e) => setPasteText(e.target.value)} rows={6} autoFocus className="font-mono text-sm" aria-label={t("desktop.pasteTitle")} />
            </Modal>
            <Modal
                isOpen={typeOpen}
                onClose={() => setTypeOpen(false)}
                title={t("desktop.typeText.title")}
                description={t("desktop.typeText.description")}
                icon={<TextCursorInput />}
                size="lg"
                footer={
                    <>
                        <Button variant="outline" onClick={() => setTypeOpen(false)}>{t("common.cancel")}</Button>
                        <Button onClick={sendTyped} disabled={!typeText}>{t("desktop.typeText.send")}</Button>
                    </>
                }
            >
                <Textarea value={typeText} onChange={(e) => setTypeText(e.target.value)} rows={4} autoFocus className="text-sm" aria-label={t("desktop.typeText.title")} />
                <p className="mt-2 text-xs text-muted-foreground">{t("desktop.typeText.hint")}</p>
            </Modal>
        </div>
    );
}

type PageState = ReturnType<typeof useDesktopPage>["state"];
type PageActions = ReturnType<typeof useDesktopPage>["actions"];

const CLIPBOARD_HINT: Record<"guacd" | "rustdesk", Record<ClipboardPolicy, TranslationKey>> = {
    guacd: { both: "desktop.clipboard.hint.both", to_remote: "desktop.clipboard.hint.toRemote", off: "desktop.clipboard.hint.off" },
    rustdesk: { both: "desktop.clipboard.hint.rdBoth", to_remote: "desktop.clipboard.hint.rdToRemote", off: "desktop.clipboard.hint.off" },
};

/**
 * 剪貼簿方向：每個人自己選（存在帳號上，偏好設定裡是同一個值），超過站台上限的選項關掉並說明。
 * The clipboard direction: the user's own (saved on the account, the same value as in Preferences); choices above
 * the site's limit are disabled and the hint says why.
 */
function ClipboardField({ state, actions, rustdesk }: { state: PageState; actions: PageActions; rustdesk: boolean }) {
    const { t } = useI18n();
    const { clipboard } = state;
    const options = CLIPBOARD_VALUES.map((v) => ({ value: v, label: t(CLIPBOARD_LABEL[v]), disabled: !clipboardAllowed(v, clipboard.limit) }));
    const hint = (
        <>
            {t(CLIPBOARD_HINT[rustdesk ? "rustdesk" : "guacd"][clipboard.effective])}
            {clipboard.limit !== "both" && <> {t("desktop.clipboard.limited", { limit: t(CLIPBOARD_LABEL[clipboard.limit]) })}</>}
        </>
    );
    return (
        <Field label={t("desktop.field.clipboard")} hint={hint}>
            <Segmented options={options} value={clipboard.effective} onChange={(v) => void actions.setClipboard(v)} fullWidth aria-label={t("desktop.field.clipboard")} />
        </Field>
    );
}

function ConnectPanel({ state, actions, onInfo, onCompare }: { state: PageState; actions: PageActions; onInfo: () => void; onCompare: () => void }) {
    const { t, tn } = useI18n();
    const { tunnels, loading, tunnel, host, form, phase, failure, canConnect, address, savedLogins, savedLogin, quality, isRustDesk } = state;
    const busy = phase === "starting";
    // 預熱畫面元件的 chunk（與填表並行）；RustDesk 是 vendored 的核心。/ Warm up the viewer chunk (the RustDesk core in that mode).
    useEffect(() => { void (isRustDesk ? loadRustDeskCore() : loadGuacamole()).catch(() => undefined); }, [isRustDesk]);

    if (loading) return <div className={cn(CARD, "p-8 text-center text-sm text-muted-foreground")}>{t("common.loading")}</div>;
    if (tunnels.length === 0) return null;

    const qualityOptions: { value: DesktopQuality; label: string }[] = [
        { value: "auto", label: t("desktop.quality.auto") },
        { value: "speed", label: t("desktop.quality.speed") },
        { value: "sharp", label: t("desktop.quality.sharp") },
    ];
    const noAccounts = !!tunnel && tunnel.usernames.length === 0;
    // 對 WSL 裝置本身開 RDP：先說 127.0.0.1 在 WSL 裡指的是什麼（不等到連線失敗）。/ RDP to a WSL device itself: explain 127.0.0.1 up front.
    const wslRdp = form.protocol === "rdp" && !host && isWslKernel(tunnel?.endpoint?.facts?.kernel);

    return (
        <form
            className={cn(CARD, "space-y-5 p-4 sm:p-6")}
            onSubmit={(e) => {
                e.preventDefault();
                if (canConnect) void actions.connect();
            }}
        >
            {failure && phase === "failed" && (
                <Callout tone="danger">
                    <p>{t(failure.key, failure.vars)}</p>
                    {failure.hint && <p className="mt-1.5">{t(failure.hint.key, failure.hint.vars)}</p>}
                    <button type="button" onClick={onInfo} className="mt-1 text-sm text-destructive underline underline-offset-2">
                        {t("desktop.showWhere")}
                    </button>
                </Callout>
            )}

            {/* 路徑圖就是表單的前半：裝置、帳號、目標、協定、埠都在對應的節點裡選。/ The path diagram holds the device, account, target, protocol and port. */}
            <DesktopPathPicker state={state} actions={actions} onCompare={onCompare} />

            {wslRdp && !(failure && phase === "failed") && (
                <Callout tone="info" title={t("desktop.wsl.title")}>
                    {t("desktop.wsl.body")}
                </Callout>
            )}

            {/* 欄寬一定要 minmax(0,…)：RustDesk 的 ssh 指令很長，不然會把整張表單撐出手機畫面。/ minmax(0,…) keeps the long ssh command from widening the form past a phone screen. */}
            <div className="grid grid-cols-[minmax(0,1fr)] gap-4 sm:grid-cols-2">
                <Field label={t("desktop.field.quality")} hint={isRustDesk ? t("desktop.rustdesk.qualityHint") : t(QUALITY_HINT[quality])}>
                    <Segmented options={qualityOptions} value={quality} onChange={actions.setQuality} fullWidth aria-label={t("desktop.field.quality")} />
                </Field>

                <ClipboardField state={state} actions={actions} rustdesk={isRustDesk} />

                <DisplayField state={state} />

                {soundAvailable(form.protocol) && (
                    <Field label={t("desktop.field.sound")} hint={t(isRustDesk ? "desktop.sound.hintRd" : "desktop.sound.hintRdp")}>
                        <Switch checked={state.audio} onCheckedChange={(on) => actions.setAudio(on)} size="sm">{state.audio ? t("desktop.sound.on") : t("desktop.sound.off")}</Switch>
                    </Field>
                )}

                {savedLogins.length > 0 && (
                    <Field label={t("desktop.field.saved")} hint={t(isRustDesk ? "desktop.field.savedHintRd" : "desktop.field.savedHint")}>
                        <SelectBox value={form.savedId ? String(form.savedId) : ""} onValueChange={(v) => actions.update({ savedId: v ? Number(v) : null })}>
                            <option value="">{t("desktop.field.savedNone")}</option>
                            {savedLogins.map((c) => (
                                <option key={c.id} value={c.id}>{c.label}{c.login ? ` (${c.login})` : ""}</option>
                            ))}
                        </SelectBox>
                    </Field>
                )}

                {isRustDesk ? (
                    <>
                        {savedLogin ? (
                            <div className="flex flex-col justify-center gap-2 rounded-md border border-border bg-surface px-3 py-2.5 text-sm">
                                <span className="flex flex-wrap items-center gap-2 text-foreground">
                                    <KeyRound size={15} className="text-muted-foreground" aria-hidden />
                                    <span>{tn("desktop.savedUsesRd", { label: <strong>{savedLogin.label}</strong> })}</span>
                                </span>
                                <span className="text-xs text-muted-foreground">{t("desktop.savedNoteRd")}</span>
                                <button type="button" onClick={() => void actions.forgetSaved(savedLogin.id)} className="self-start text-xs text-destructive underline-offset-2 hover:underline">
                                    {t("desktop.savedForget")}
                                </button>
                            </div>
                        ) : (
                            <Field label={t("desktop.field.rdPassword")} hint={t("desktop.field.rdPasswordHint")}>
                                <Input type="password" value={form.password} onChange={(e) => actions.update({ password: e.target.value })} autoComplete="off" />
                            </Field>
                        )}
                        {!savedLogin && (
                            <label className="flex items-start gap-2 self-center text-sm text-foreground">
                                <input type="checkbox" className="mt-1 size-4 accent-primary" checked={form.save} onChange={(e) => actions.update({ save: e.target.checked })} />
                                <span>
                                    {t("desktop.saveLogin")}
                                    <span className="block text-xs text-muted-foreground">{t("desktop.saveLoginHintRd")}</span>
                                </span>
                            </label>
                        )}
                        {!savedLogin && form.save && (
                            <Field label={t("desktop.saveLabel")} addon={t("common.optional")}>
                                <Input value={form.saveLabel} onChange={(e) => actions.update({ saveLabel: e.target.value })} placeholder={`RustDesk@${host ? host.address : tunnel?.name ?? ""}`} maxLength={100} />
                            </Field>
                        )}
                        <div className="sm:col-span-2">
                            <RustDeskPanel state={state} actions={actions} />
                        </div>
                    </>
                ) : savedLogin ? (
                    <div className="flex flex-col justify-center gap-2 rounded-md border border-border bg-surface px-3 py-2.5 text-sm sm:col-span-2">
                        <span className="flex flex-wrap items-center gap-2 text-foreground">
                            <KeyRound size={15} className="text-muted-foreground" aria-hidden />
                            <span>{tn("desktop.savedUses", { label: <strong>{savedLogin.label}</strong>, login: <code className="font-mono text-xs">{savedLogin.login || "—"}{savedLogin.domain ? ` @ ${savedLogin.domain}` : ""}</code> })}</span>
                        </span>
                        <span className="text-xs text-muted-foreground">{t("desktop.savedNote")}</span>
                        <button type="button" onClick={() => void actions.forgetSaved(savedLogin.id)} className="self-start text-xs text-destructive underline-offset-2 hover:underline">
                            {t("desktop.savedForget")}
                        </button>
                    </div>
                ) : (
                    <>
                    <Field label={form.protocol === "rdp" ? t("desktop.field.login") : t("desktop.field.loginVnc")} addon={form.protocol === "vnc" ? t("common.optional") : undefined}>
                        <Input value={form.login} onChange={(e) => actions.update({ login: e.target.value })} autoComplete="off" autoCapitalize="off" spellCheck={false} />
                    </Field>

                    <Field label={t("desktop.field.password")} hint={t("desktop.credentialsNote")}>
                        <Input type="password" value={form.password} onChange={(e) => actions.update({ password: e.target.value })} autoComplete="off" />
                    </Field>

                    {form.protocol === "rdp" && (
                        <Field label={t("desktop.field.domain")} addon={t("common.optional")}>
                            <Input value={form.domain} onChange={(e) => actions.update({ domain: e.target.value })} autoComplete="off" autoCapitalize="off" spellCheck={false} />
                        </Field>
                    )}
                        <label className="flex items-start gap-2 text-sm text-foreground sm:col-span-2">
                            <input type="checkbox" className="mt-1 size-4 accent-primary" checked={form.save} onChange={(e) => actions.update({ save: e.target.checked })} />
                            <span>
                                {t("desktop.saveLogin")}
                                <span className="block text-xs text-muted-foreground">{t("desktop.saveLoginHint")}</span>
                            </span>
                        </label>
                        {form.save && (
                            <Field label={t("desktop.saveLabel")} addon={t("common.optional")}>
                                <Input value={form.saveLabel} onChange={(e) => actions.update({ saveLabel: e.target.value })} placeholder={`${form.login || form.protocol.toUpperCase()}@${host ? host.address : tunnel?.name ?? ""}`} maxLength={100} />
                            </Field>
                        )}
                    </>
                )}
            </div>

            {noAccounts && tunnel && <Callout tone="warning">{t(isRustDesk ? "desktop.rustdesk.noAccounts" : "desktop.noAccounts", { name: tunnel.name })}</Callout>}

            <div className="flex flex-col gap-3 border-t border-border pt-4 sm:flex-row sm:items-center sm:justify-between">
                <button type="button" onClick={onInfo} className="flex min-w-0 items-start gap-1.5 text-left text-xs text-muted-foreground hover:text-foreground">
                    <Info size={14} className="mt-px shrink-0" aria-hidden />
                    <span className="min-w-0 [overflow-wrap:anywhere]">{t("desktop.pathSummary", { device: tunnel?.name ?? "—", target: host ? address : t("desktop.targetDeviceShort", { address }) })}</span>
                </button>
                <Button type="submit" disabled={!canConnect || busy} className="sm:min-w-40">
                    <ScreenShare size={16} /> {busy ? t("desktop.connecting") : isRustDesk ? t("desktop.rustdesk.connectBrowser") : t("desktop.connect")}
                </Button>
            </div>
        </form>
    );
}

/**
 * RustDesk 的說明與「用 app」的路（收起）：從裝置檢查 Direct IP 埠、跑 ssh -L、用 app 連 127.0.0.1。指令和命令表同一套產生器。
 * The RustDesk notes plus the native-app path behind a disclosure: probe the port from the device, run ssh -L,
 * connect the app to 127.0.0.1. The command comes from the same generator as the command sheet.
 */
function RustDeskPanel({ state, actions }: { state: PageState; actions: PageActions }) {
    const { t, tn } = useI18n();
    const { tunnel, host, form, address, probeState, connectTarget, canProbe, phase, failure, rdReady } = state;
    const [open, setOpen] = useState(false);
    const probing = probeState.state === "checking";
    const port = isValidPort(form.port) ? form.port : String(RUSTDESK_PORT);
    const params = { lanHost: host ? host.address : "localhost", remotePort: port, localPort: port };
    const segments = connectTarget ? buildSegments("rustdesk", params, connectTarget, { background: false, keepAlive: true, exitOnFailure: false }) : null;
    const appAddr = port === String(RUSTDESK_PORT) ? "127.0.0.1" : `127.0.0.1:${port}`;
    const sheetHref = tunnel ? `/tunnels/cheatsheet?tunnel=${tunnel.id}&recipe=rustdesk&lanHost=${encodeURIComponent(params.lanHost)}&remotePort=${port}&localPort=${port}` : "/tunnels/cheatsheet";
    const code = (s: string) => <code className="rounded-md bg-background px-1.5 py-0.5 font-mono text-[0.9em] text-foreground ring-1 ring-border">{s}</code>;
    const stepClass = "flex gap-3 text-sm leading-relaxed";
    const num = (n: number, done?: boolean) => (
        <span className={cn("mt-0.5 grid size-5 shrink-0 place-items-center rounded-full text-xs tabular-nums", done ? "bg-success text-success-foreground" : "bg-muted text-muted-foreground")} aria-hidden>{n}</span>
    );

    // 準備清單：探測、上一次連線失敗、這次有沒有連上過。/ The readiness checklist's inputs.
    const setupInput = {
        probe: probeState.state,
        probeFailure: probeState.failure?.key ?? null,
        failure: phase === "failed" ? failure?.key ?? null : null,
        connected: rdReady,
    };
    const setup = setupStatus(setupInput);
    // 第 1 步自己會說有沒有回應；這一行只講「檢查中」和隧道那段的問題。/ Step 1 tells the answer; this line covers checking and tunnel problems.
    const probeLine = probing
        ? { tone: "muted" as const, text: t("desktop.rdSetup.checkingLine") }
        : tunnelProblem(setupInput) && probeState.failure
          ? { tone: "danger" as const, text: t(probeState.failure.key, probeState.failure.vars) }
          : null;

    return (
        <div className="space-y-4">
            <Callout tone="info">
                <p>{t("desktop.rustdesk.intro")}</p>
            </Callout>
            <RustDeskSetup status={setup} port={port} probeLine={probeLine} canCheck={canProbe} checking={probing} onCheck={() => void actions.runProbe()} soundFromMac={state.audio && isMacPlatform(state.rdPlatform)} />
            <div className="rounded-md border border-border bg-surface">
                <button type="button" onClick={() => setOpen((o) => !o)} aria-expanded={open} className="flex w-full items-center gap-2 px-3 py-2.5 text-left text-sm text-foreground">
                    <ChevronDown size={15} className={cn("shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} aria-hidden />
                    <span className="flex-1">{t("desktop.rustdesk.app")}</span>
                </button>
                {open && (
                    <div className="space-y-4 border-t border-border px-3 py-3">
                        <p className="text-sm text-muted-foreground">{t("desktop.rustdesk.appIntro")}</p>
                        <ol className="space-y-3">
                            <li className={stepClass}>
                                {num(1, probeState.state === "ok")}
                                <span className="min-w-0 flex-1 space-y-2 text-foreground">
                                    <span className="block">{t("desktop.rustdesk.step2")}</span>
                                    <Button type="button" size="sm" variant="outline" disabled={!canProbe} onClick={() => void actions.runProbe()}>
                                        {probing ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />} {probing ? t("desktop.rustdesk.checking") : t("desktop.rustdesk.check")}
                                    </Button>
                                    {probeState.state === "ok" && (
                                        <span className="flex items-center gap-1.5 text-success"><CheckCircle2 size={15} aria-hidden /> {t("desktop.rustdesk.reachable", { address })}</span>
                                    )}
                                    {probeState.state === "failed" && probeState.failure && (
                                        <span className="flex items-start gap-1.5 text-destructive"><XCircle size={15} className="mt-0.5 shrink-0" aria-hidden /> <span>{t(probeState.failure.key, probeState.failure.vars)}</span></span>
                                    )}
                                </span>
                            </li>
                            <li className={stepClass}>
                                {num(2)}
                                <span className="min-w-0 flex-1 space-y-2 text-foreground">
                                    <span className="block">{t("desktop.rustdesk.step3")}</span>
                                    {segments ? <CommandBar segments={segments} /> : <span className="block text-xs text-muted-foreground">{t("common.loading")}</span>}
                                    <Link href={sheetHref} prefetch={false} className="inline-flex items-center gap-1 text-xs text-primary underline-offset-2 hover:underline">
                                        <ExternalLink size={12} aria-hidden /> {t("desktop.rustdesk.sheetLink")}
                                    </Link>
                                </span>
                            </li>
                            <li className={stepClass}>{num(3)}<span className="text-foreground">{tn("desktop.rustdesk.step4", { addr: code(appAddr) })}</span></li>
                        </ol>
                    </div>
                )}
            </div>
        </div>
    );
}

/**
 * 連線前的「顯示」欄：目前的預設（縮放 · 解析度怎麼來）+ 這種方式什麼會跟著視窗；改在偏好設定裡（和連線中的「顯示」選單同一份）。
 * The connect form's Display field: the current defaults, what follows the window for this way, and a link to change them.
 */
function DisplayField({ state }: { state: PageState }) {
    const { t } = useI18n();
    const { display, form } = state;
    const follows = followsWindow(display, form.protocol);
    const scale = display.scale === "custom" ? `${display.percent}%` : t(SCALE_LABEL[display.scale]);
    const res = form.protocol === "rdp"
        ? (follows ? t("desktop.display.sum.window") : t("desktop.display.sum.fixed", { size: sizeLabel(display.fixed) }))
        : form.protocol === "vnc" && follows ? t("desktop.display.sum.vncAsk") : t("desktop.display.sum.remote");
    const hint: TranslationKey = form.protocol === "rdp" ? "desktop.display.dynamic.rdp" : form.protocol === "vnc" ? "desktop.display.dynamic.vnc" : "desktop.display.dynamic.rustdesk";
    return (
        <Field label={t("desktop.display.title")} hint={t(hint)}>
            <div className="flex min-h-9 flex-wrap items-center gap-x-2 gap-y-1">
                <span className="min-w-0 flex-1 text-sm text-foreground">
                    {scale} · {res}{display.hidpi && form.protocol !== "rustdesk" ? " · HiDPI" : ""}
                </span>
                <Button type="button" size="sm" variant="outline" onClick={() => openPreferences("desktop")}>
                    <Settings2 size={14} /> {t("desktop.display.change")}
                </Button>
            </div>
        </Field>
    );
}
