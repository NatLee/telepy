"use client";

/**
 * 遠端桌面頁（`/tunnels/desktop?tunnel=<id>[&lanHost=<id>]`）：在瀏覽器裡看、操作裝置（或它區網裡主機）的
 * RDP / VNC 桌面。沒連線時是表單（DesktopConnectForm）；連上後是畫面 + 一條工具列（DesktopToolbar），調整的東西全在
 * 「設定」面板裡（DesktopSettingsPanel：蓋在畫面上，畫面框不變）。觸控裝置多兩顆：鍵盤（叫出原生鍵盤，上方有一排補充鍵）與
 * 指標 / 觸控模式（和遠端瀏覽器同一個選擇）；手機上一連上就佔滿視窗（頁面裡畫面只剩一小塊）。「怎麼運作」打開即時路徑圖，
 * 顯示現在在哪一段、卡在哪一段。RustDesk 預設在瀏覽器裡連（RustDeskViewer：vendored 的 RustDesk 核心 + Telepy 的中繼）。
 * Remote desktop page: the connect form (DesktopConnectForm) while idle; once connected the picture and one toolbar
 * (DesktopToolbar), with everything adjustable in the Settings panel (DesktopSettingsPanel, laid over the picture so its
 * frame keeps its size). Touch devices get a keyboard and a pointer / touch button, and phones fill the window on
 * connect. RustDesk connects in the browser by default (RustDeskViewer).
 */
import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import { ClipboardPaste, Hand, Info, Keyboard, MousePointer2, Plus, Route, ScreenShare, TextCursorInput, X } from "lucide-react";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { TOUCH_MODE_KEY, type TouchMode } from "@/lib/touchpad";
import { CoverHost } from "@/components/desktop/CoverHost";
import { RustDeskFiles } from "@/components/desktop/RustDeskFiles";
import { hasAudioDecoder, streamRows } from "@/lib/desktopStreams";
import { EMPTY_SNAPSHOT, isMacPlatform, soundReport, type SoundSnapshot } from "@/lib/desktopSound";
import { SoundButton } from "@/components/desktop/SoundButton";
import { IDLE_ACTIVITY, type FileActivity } from "@/lib/rustdeskFileOps";
import { PageHeader } from "@/components/layout/PageHeader";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Modal } from "@/components/ui/Modal";
import { Textarea } from "@/components/ui/textarea";
import { CopyButton } from "@/components/ui/CopyButton";
import { useToast } from "@/components/ui/Toast";
import { DesktopViewer, type DesktopViewerHandle } from "@/components/desktop/DesktopViewer";
import { RustDeskViewer, type RustDeskQuality, type RustDeskViewerHandle } from "@/components/desktop/RustDeskViewer";
import { DesktopInfoDialog } from "@/components/desktop/DesktopInfoDialog";
import { DesktopConnectForm } from "@/components/desktop/DesktopConnectForm";
import { ConnectionWaysDialog } from "@/components/desktop/ConnectionWays";
import { wayFor } from "@/lib/connectionWays";
import { DesktopStatsButton } from "@/components/desktop/DesktopStats";
import { DesktopSettingsPanel, type ChainView, type ScreenPick } from "@/components/desktop/DesktopSettingsPanel";
import { DesktopToolbar } from "@/components/desktop/DesktopToolbar";
import { TOOL } from "@/components/flow/SessionBar";
import { EMPTY_ZOOM, type ZoomInfo } from "@/hooks/useDesktopZoom";
import { followsWindow, requestedSize } from "@/lib/desktopDisplay";
import { viewNoteKey } from "@/components/remote/ConnectionBar";
import { measureScreen } from "@/components/remote/ResolutionChain";
import { useInertPage } from "@/hooks/useInertPage";
import { useWakeLock } from "@/hooks/useWakeLock";
import { useImmersive } from "@/hooks/useImmersive";
import type { FlowContext } from "@/components/desktop/DesktopFlow";
import { useDesktopPage } from "@/hooks/useDesktopPage";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { clipboardAllowed, isValidPort, type DesktopMode, type DesktopPhase, type DesktopQuality } from "@/lib/desktop";
import { screenChoices, splitChoices, type ScreenChoice } from "@/lib/desktopScreens";
import { hostName } from "@/lib/lanConnect";
import type { TranslationKey } from "@/locales/en";

const CARD = "rounded-xl border border-border bg-card shadow-card";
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
const SCREEN_TALL = "h-[calc(100dvh-11rem)] min-h-80 @min-[59rem]:h-[calc(100dvh-8.5rem)]";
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
    // 畫面蓋住整頁時，底下的頁面 Tab 走不到。/ While the picture covers the page, Tab cannot reach what is under it.
    const pageRef = useRef<HTMLDivElement | null>(null);
    // 用 state 接：CoverHost 晚一拍才畫出這一塊，用 ref 的話連上那一刻的 effect 拿到的是 null，就不會捲。
    // Held in state: CoverHost draws this block one step later, so with a ref the effect on connecting found null and never scrolled.
    const [card, setCard] = useState<HTMLDivElement | null>(null);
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
    // 換了連線：還沒送出的文字不留給下一台，開著的對話框也關上（在 render 裡調整，不用 effect）。
    // Another connection: text not sent yet is not kept for the next device, and an open dialog closes (adjusted during render).
    const [mutedState, setMuted] = useState<{ sid: string; muted: boolean } | null>(null);
    const [draftFor, setDraftFor] = useState(liveId);
    if (draftFor !== liveId) {
        setDraftFor(liveId);
        setPasteOpen(false);
        setPasteText("");
        setTypeOpen(false);
        setTypeText("");
        // 自己接回的是同一個桌面：關掉的聲音不會自己又響起來。/ Taken up again by itself it is the same desktop: sound that was muted stays muted.
        if (liveId !== null) setMuted(state.resumed && mutedState ? { sid: liveId, muted: mutedState.muted } : null);
    }
    const remoteClip = remoteClipState && liveId !== null && remoteClipState.sid === liveId ? remoteClipState.text : null;
    // 版面：頁面裡 / 佔滿瀏覽器視窗（蓋住側欄與頁首，工具列還在）/ 全螢幕（工具列收成頂端的連線列，畫面框 = 整個螢幕）。
    // The layout: in the page, filling the browser window (toolbar stays), or full screen (the toolbar becomes the
    // connection bar at the top edge, so the picture frame is the whole screen).
    const view = useImmersive(liveId !== null);
    useInertPage(view.covering, pageRef);
    // 從按下連線就要：Safari 只在點擊的當下給，等畫面出來可能已經太晚。/ From the tap on Connect: Safari grants it only right after a tap, and by the time the picture is up it may be too late.
    useWakeLock(state.phase === "starting" || state.phase === "connecting" || state.phase === "connected" || state.resuming);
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
        if (liveId && !view.covering) card?.scrollIntoView({ block: "start" });
    }, [liveId, view.covering, card]);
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
    // 框選完（或取消）：框選層收走時焦點會掉在 body 上，還給畫面。/ After selecting an area (or giving up): the layer took the focus with it, so the picture gets it back.
    const wasSelecting = useRef(false);
    useEffect(() => {
        if (wasSelecting.current && !selecting) {
            // 觸控裝置上焦點 = 鍵盤，所以給「設定」按鈕。/ On touch devices focus means the keyboard, so the Settings button gets it.
            if (coarse) document.querySelector<HTMLElement>("[data-settings-button]")?.focus({ preventScroll: true });
            else viewerRef.current?.focus();
        }
        wasSelecting.current = selecting;
    }, [selecting, coarse]);
    const noteKey = viewNoteKey(view.kind, view.keysLocked);
    const barNote = noteKey ? t(noteKey) : null;
    // ⌘（Mac）或 Win：補充鍵列上那顆鍵的字。/ ⌘ for a Mac, Win otherwise: the label on the extra keys row.
    const metaLabel = (session ? screens.os === "Darwin" : isMacPlatform(rdInfo?.platform ?? "")) ? "⌘" : "Win";
    // 解析度鏈（設定面板開著時量）：跟著框走的 session（RDP、要求改大小的 VNC）與固定大小的 RDP 有「向遠端要的」，
    // 其餘（一般 VNC、RustDesk）由遠端決定。和 viewer 實際送出的是同一個算式（requestedSize）。
    // The resolution chain, measured while the Settings panel is open: a session that follows the frame, or an RDP session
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
    // 「解析度跟著視窗」（設定面板）：RDP 是帳號上的解析度選擇，一開始就跟著視窗的 session 連線中就能切（改成固定 = 送一次
    // 固定的大小）；一開始就固定的 session（中繼不收 size）和 VNC（連線時就決定要不要請遠端改）要下次連線才生效；RustDesk 做不到。
    // "Resolution follows the window" (Settings panel): for RDP it is the account's resolution choice, live in a session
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
        const viewer = viewerRef.current;
        if (!pasteText || !viewer) return;
        viewer.sendClipboard(pasteText);
        setPasteOpen(false);
        setPasteText("");
        showSuccess(t("desktop.pasteSent"));
        // 等對話框放開焦點。/ Once the dialog lets go of the focus.
        setTimeout(() => viewerRef.current?.focus(), 0);
    };
    const sendTyped = () => {
        const viewer = viewerRef.current ?? rdViewerRef.current;
        if (!typeText || !viewer) return;
        viewer.typeText(typeText);
        setTypeOpen(false);
        setTypeText("");
        showSuccess(t("desktop.typeText.sent"));
        // 等對話框放開焦點。/ Once the dialog lets go of the focus.
        setTimeout(() => (viewerRef.current ?? rdViewerRef.current)?.focus(), 150);
    };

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
    const isDeviceDesktop = !!session && session.target.lan_host_id === null;
    // RustDesk：畫質預設換了就告訴核心（連上時套一次）。/ RustDesk: push the quality profile to the core (once on connect too).
    useEffect(() => {
        if (rdSession && connected) rdViewerRef.current?.setQuality(RD_QUALITY[quality]);
    }, [rdSession, connected, quality]);
    const rdCurrent = rdInfo?.displays[rdInfo.currentDisplay] ?? null;
    const rdDisplay = rdCurrent ? { width: rdCurrent.width, height: rdCurrent.height } : null;

    // 工具列下面：手勢說明、遠端剛複製的文字。/ Under the toolbar: the gesture hint and what was just copied on the remote.
    const barBelow = (showClip: boolean) => (
        <>
            {touchHint}
            {remoteClip !== null && showClip && (
                <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-xs text-muted-foreground">
                    <span className="shrink-0">{t("desktop.remoteClipboard")}</span>
                    <span className="min-w-0 flex-1 truncate font-mono text-foreground">{remoteClip}</span>
                    <CopyButton value={remoteClip} />
                </div>
            )}
        </>
    );
    const focusPicture = () => {
        // 觸控裝置上焦點 = 叫出鍵盤，不自己給。/ On touch devices focus means the keyboard, so it is not given back by itself.
        const viewer = viewerRef.current ?? rdViewerRef.current;
        if (coarse || !viewer) return false;
        viewer.focus();
        return true;
    };
    const sized = (size: { width: number; height: number }) => `${size.width}×${size.height}`;
    // 「設定」面板最上面：看哪個螢幕。VNC = 偵測到的 / 等分 / 自己框的；RustDesk = 對方回報的。
    // The top of the Settings panel: which screen. VNC: detected, even splits, your own area; RustDesk: what the peer reports.
    const vncNote = (() => {
        if (screens.state === "loading") return { text: t("desktop.screen.detecting"), bad: false };
        if (screens.state === "failed") return { text: t("desktop.screen.failed"), bad: true };
        if (screens.state === "changed") return { text: t("desktop.screen.changed"), bad: true };
        return choices.length === 0 ? { text: t(isDeviceDesktop ? "desktop.screen.single" : "desktop.screen.lanNote"), bad: false } : null;
    })();
    const option = (c: ScreenChoice, label: string, size = true) => <option key={c.id} value={c.id} data-hint={size ? sized(c.viewport) : undefined}>{label}</option>;
    const vncScreens: ScreenPick | null = session?.protocol !== "vnc" ? null : {
        value: chosen?.id ?? "",
        onPick: actions.setViewportId,
        options: (
            <>
                <option value="" data-hint={framebuffer ? sized(framebuffer) : undefined}>{t("desktop.screen.whole")}</option>
                {customArea && <option value="custom" data-hint={sized(customArea)}>{t("desktop.screen.custom")}</option>}
                {choices.some((c) => !c.guessed) && choices.filter((c) => !c.guessed).map((c) => option(c, `${choiceLabel(c)}${c.primary ? ` · ${t("desktop.screen.primary")}` : ""}`))}
                {choices.some((c) => c.guessed) && <optgroup label={t("desktop.screen.guessed")}>{choices.map((c, i) => c.guessed && option(c, `${i + 1} · ${choiceLabel(c)}`, false))}</optgroup>}
                {splits.length > 0 && <optgroup label={t("desktop.screen.split")}>{splits.map((c) => option(c, choiceLabel(c)))}</optgroup>}
            </>
        ),
        area: { has: !!customArea, select: actions.startSelecting, forget: actions.forgetArea },
        detect: isDeviceDesktop ? { busy: screens.state === "loading", run: () => void actions.detectScreens() } : null,
        note: vncNote,
    };
    const rdScreens: ScreenPick | null = rdInfo && rdInfo.displays.length > 1 ? {
        value: String(rdInfo.currentDisplay),
        onPick: (v) => rdViewerRef.current?.switchDisplay(Number(v)),
        options: rdInfo.displays.map((d, i) => <option key={i} value={String(i)} data-hint={sized(d)}>{t("desktop.screen.display", { n: i + 1 })}</option>),
        area: null,
        detect: null,
        note: null,
    } : null;
    const settingsPanel = (rustdesk: boolean) => (
        <DesktopSettingsPanel
            state={state}
            actions={actions}
            screen={rustdesk ? rdScreens : vncScreens}
            info={zoomInfo}
            commands={() => (viewerRef.current ?? rdViewerRef.current)?.zoom}
            resolution={resolution}
            follow={followSwitch}
            rustdesk={rustdesk}
            sound={session?.protocol === "rdp"}
            view={view}
            onOpen={recomputeChoices}
            focusPicture={focusPicture}
            disabled={!connected || selecting}
        />
    );
    // 兩種畫面的工具列共用的部分。/ What both kinds of picture give the toolbar.
    const bar = {
        view,
        note: barNote,
        focusPicture,
        connected,
        selecting,
        name: host ? hostName(host) : tunnel?.name ?? t("desktop.flow.device"),
        // 連上的是當初送出的那個埠，不是表單現在寫的。/ The port that was connected to, not what the form says by now.
        detail: `${MODE_LABEL[form.protocol]} ${(session ?? rdSession)?.target.port ?? form.port}`,
        title: host && tunnel ? `${targetLabel} · ${t("connect.via", { device: tunnel.name })}` : targetLabel,
        elapsedMs: connected && connectedAt ? now - connectedAt : null,
        touchTools,
        coarse,
        onType: () => setTypeOpen(true),
        onInfo: () => setInfoOpen(true),
        onEnd: () => { (viewerRef.current ?? rdViewerRef.current)?.disconnect(); actions.stop(); },
    };
    const waiting = !connected && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/80 p-4 text-center text-sm text-white">
            <span className="size-8 animate-spin rounded-full border-2 border-white/30 border-t-white" aria-hidden />
            <span>{t("desktop.flow.now.connecting")}</span>
            <Button size="sm" variant="secondary" onClick={() => setInfoOpen(true)}>
                <Info size={15} /> {t("desktop.whatsHappening")}
            </Button>
        </div>
    );

    return (
        <div ref={pageRef} className="animate-fade-in-up space-y-6">
            <PageHeader icon={<ScreenShare />} title={t("desktop.title")} description={t("desktop.description")} actions={!session && !rdSession && headerActions} />

            {session ? (
                <CoverHost covering={view.covering} slotClassName="" ref={setCard} className={cn("@container flex scroll-mt-[4.5rem] flex-col overflow-hidden", view.covering ? FILLED : CARD)}>
                    <DesktopToolbar
                        {...bar}
                        below={barBelow(clipboard === "both")}
                        stats={connected && <DesktopStatsButton stats={stats} unstable={unstable} now={now} framebuffer={framebuffer} viewport={viewport} scale={scale} />}
                        onCtrlAltDel={session.protocol === "rdp" ? () => viewerRef.current?.sendCtrlAltDel() : null}
                        onPaste={clipboard !== "off" ? () => setPasteOpen(true) : null}
                        sound={session.audio && sound && (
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
                        files={null}
                        settings={settingsPanel(false)}
                    />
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
                        {waiting}
                    </div>
                </CoverHost>
            ) : rdSession ? (
                <CoverHost covering={view.covering} slotClassName="" ref={setCard} className={cn("@container flex scroll-mt-[4.5rem] flex-col overflow-hidden", view.covering ? FILLED : CARD)}>
                    <DesktopToolbar
                        {...bar}
                        below={barBelow(true)}
                        stats={connected && <DesktopStatsButton stats={stats} unstable={unstable} now={now} framebuffer={rdDisplay} viewport={null} scale={null} engine="rustdesk" />}
                        onCtrlAltDel={() => rdViewerRef.current?.sendCtrlAltDel()}
                        onPaste={null}
                        sound={sound && (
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
                        files={{ open: filesOpen, allowed: fileTransfer, toggle: () => setFilesFor(filesOpen ? null : rdSession.session_id) }}
                        settings={settingsPanel(true)}
                    />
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
                        {waiting}
                    </div>
                    {filesOpen && (
                        <div className="h-96 shrink-0 border-t border-border lg:h-auto lg:w-80 lg:border-l lg:border-t-0">
                            <RustDeskFiles parent={rdSession} password={rdPassword} onClose={() => setFilesFor(null)} onStateChange={setFilesOpenNow} onActivity={setFileActivity} deviceName={tunnel?.name} />
                        </div>
                    )}
                    </div>
                </CoverHost>
            ) : (
                <DesktopConnectForm state={state} actions={actions} onInfo={() => setInfoOpen(true)} onCompare={() => setWaysOpen(true)} />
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
