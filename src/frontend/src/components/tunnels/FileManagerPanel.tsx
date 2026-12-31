"use client";

/**
 * 檔案管理面板（終端機頁的側欄 / 手機的檔案畫面）：列目錄（WebSocket）+ 檔案操作（REST，見 useFileOps）。
 * - 點一下開啟（資料夾進去、檔案預覽 / 編輯）；勾選框、Ctrl/⌘+點、Shift+點多選，選了就出現批次列。
 * - 從桌面拖檔案進來上傳（同時 2 個、每個有進度）；把列拖到資料夾上就是搬過去（拖到「上一層」按鈕 = 搬到上一層）。
 * - 鍵盤：Enter 開啟、Backspace 上一層、F2 改名、Delete 刪除、Ctrl/⌘+A 全選、↑↓ 移動。
 * - 標題列的 info 按鈕打開即時路徑圖（FileFlowDialog）。
 * - 終端機頁可以讓它佔滿瀏覽器視窗（`fill`，外框由頁面搬）：這時按鍵不必先點到列表，Esc 收回側邊；「關閉檔案連線」斷開後
 *   不自己重連。
 * File manager panel (terminal side panel / phone files view): listing over the WebSocket, operations over REST.
 * Click opens; checkboxes / Ctrl-click / Shift-click select and show the bulk bar; drop files to upload, drag rows onto a
 * folder to move; keyboard shortcuts; the info button opens the live path diagram. The terminal page can let it fill the
 * browser window (`fill`; the page moves the frame): the keys then work without clicking the list first and Esc goes back
 * to the side. "Close file connection" disconnects for good, until Reconnect.
 */
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
    Archive, Copy, CornerLeftUp, Download, Eye, File, FileCode2, FilePlus2, Folder, FolderInput, FolderPlus, FolderUp, Home, Image as ImageIcon, Info, KeyRound,
    Keyboard, Link2, List, Loader2, Maximize2, MoreHorizontal, PanelRight, Pencil, RefreshCw, Trash2, TriangleAlert, Unplug, Upload, WifiOff, X, CheckCircle2, XCircle,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { RefreshButton } from "@/components/ui/refresh-button";
import { Input } from "@/components/ui/input";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { SelectBox } from "@/components/ui/select-box";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import { useToast } from "@/components/ui/Toast";
import { cn } from "@/lib/utils";
import { FileItem } from "@/types/tunnel";
import { useFileManager } from "@/hooks/useFileManager";
import { useFileOps } from "@/hooks/useFileOps";
import {
    EMPTY_SELECTION, fileKeyAction, formatBytes, imageMime, isSelected, joinPath, KEY_HINTS, languageFor, lostText, modeFromString, moveCursor, parentPath, parseMode,
    previewKind, pruneSelection, selectAll, selectOnly, selectRange, toggleSelection, uploadListRows, uploadSummary, EXIT_FILL_HINT, type Selection,
} from "@/lib/fileManager";
import { ChmodDialog, DeleteDialog, DestinationDialog, DetailsDialog, NameDialog, type Moving, type NameKind } from "@/components/files/FileDialogs";
import { FileViewerDialog, type ViewerTarget } from "@/components/files/FileViewerDialog";
import { FileFlowDialog, type LanFlowContext } from "@/components/files/FileFlowDialog";
import { ServerWait } from "@/components/flow/ServerWait";
import { WaitLine } from "@/components/flow/WaitLine";
import { readDropped } from "@/lib/droppedFiles";
import { latest, type FileWork } from "@/lib/waits";
import { continueAsks, hideKnownParts, hoursLeft, mayReplace, sameLocalFile, uploadClashes, type LocalItem, type UnfinishedUpload } from "@/lib/uploadParts";

/** 佔滿瀏覽器視窗（只有終端機頁的側欄給）。/ Filling the browser window (only the terminal page's side panel offers it). */
export interface FilesFill {
    on: boolean;
    set: (on: boolean) => void;
    /** 可以用的裝置帳號：佔滿時頁首的選單被蓋住，這裡要能換。/ The device accounts: the page header's picker is covered while filling. */
    accounts: string[];
    onAccount: (account: string) => void;
    /** 檔案用的帳號跟頁首的不一樣：沒佔滿時也留著選單，才換得回去。/ The files use another account than the header's: the picker stays at the side too, as the way back. */
    ownAccount: boolean;
    onBackToList: () => void;
}

interface FileManagerPanelProps {
    serverId: string;
    username: string;
    accessToken: string;
    initialPath?: string;
    /** 隧道名稱（info 圖用）。/ The tunnel name, for the info diagram. */
    deviceName?: string;
    /**
     * 區網主機的檔案（`username` 是 `~<代號>`）：顯示 `login@主機`、session 關了時的「重新打開」、info 圖多一跳。
     * A LAN host's files (`username` is the `~<id>` session): shows `login@host`, "Open again" once it ended, one more hop.
     */
    lan?: LanFlowContext & { onReopen: () => void };
    fill?: FilesFill;
}

/** 會改到東西、做得久的工作（刪除前的計數只在它的對話框裡說）。/ The long work that changes something (the count before a delete is told in its dialog alone). */
const CHANGES: FileWork[] = ["fileDelete", "fileCopy", "fileMove", "fileChmod"];

/** 列拖曳時帶的資料型別。/ The drag payload type for rows. */
const DND_TYPE = "application/x-telepy-files";

/** 有開著的對話框或選單。/ A dialog or menu is open. */
const overlayOpen = () => !!document.querySelector(["dialog", "alertdialog", "menu"].map((r) => `[role="${r}"][data-state="open"]`).join(","));

/**
 * 佔滿視窗時，這個按鍵是不是給檔案列表的：焦點在頁面本身或這塊面板裡，而且沒有別的東西要用它（輸入框、按鈕上的 Enter、
 * 開著的對話框或選單、已經處理過的）。
 * Whether a key pressed while filling the window is meant for the list: the focus is on the page itself or inside the
 * panel, and nothing else wants the key (a text field, Enter on a button, an open dialog or menu, one already handled).
 */
function keyIsForList(e: KeyboardEvent, panel: HTMLElement): boolean {
    if (e.defaultPrevented || e.isComposing) return false;
    const target = e.target as HTMLElement;
    if (target !== document.body && !panel.contains(target)) return false;
    if (target.closest("input:not([data-row-check]), textarea, select, [contenteditable=true]")) return false;
    if (e.key === "Enter" && target.closest("button, a, [role=button]")) return false;
    return !overlayOpen();
}

function isDir(item: FileItem): boolean {
    return item.type === "directory" || !!item.permissions?.string?.startsWith("d");
}

function bytesOf(item: FileItem): number | null {
    if (typeof item.bytes === "number") return item.bytes;
    if (typeof item.size === "number") return item.size;
    const n = Number(item.size);
    return Number.isFinite(n) ? n : null;
}

function sizeText(item: FileItem): string {
    const b = bytesOf(item);
    if (b !== null) return formatBytes(b);
    return String(item.size ?? "");
}

/** 前五個名字；不只五個就說還有幾個。/ The first five names, and how many more there are. */
function firstNames(names: string[]): string {
    return names.slice(0, 5).join(", ") + (names.length > 5 ? ` +${names.length - 5}` : "");
}

function FileIcon({ item }: { item: FileItem }) {
    if (isDir(item)) return <Folder className="text-info fill-info/15" size={16} />;
    const name = item.name.toLowerCase();
    if (/\.(zip|tar|gz|tgz|rar|7z|xz|bz2)$/.test(name)) return <Archive className="text-warning" size={16} />;
    if (imageMime(name)) return <ImageIcon className="text-success" size={16} />;
    if (languageFor(name)) return <FileCode2 className="text-muted-foreground" size={16} />;
    return <File className="text-muted-foreground" size={16} />;
}

export function FileManagerPanel({ serverId, username, accessToken, initialPath, deviceName, lan, fill }: FileManagerPanelProps) {
    const { t, tn, locale } = useI18n();
    const { showError } = useToast();
    // 選取與游標屬於某個目錄：換目錄就清掉，重新列表後拿掉已經不在的（render 時推導，不用 effect）。
    // Selection and cursor belong to one folder: cleared on a folder change, pruned after a relist (derived in render).
    const [selBox, setSelBox] = useState<{ path: string; sel: Selection; cursor: string | null }>({ path: "", sel: EMPTY_SELECTION, cursor: null });
    const [nameDlg, setNameDlg] = useState<{ kind: NameKind; initial: string } | null>(null);
    const [deleteNames, setDeleteNames] = useState<string[] | null>(null);
    const [dest, setDest] = useState<Moving | null>(null);
    const [chmodNames, setChmodNames] = useState<string[] | null>(null);
    const [detailsName, setDetailsName] = useState<string | null>(null);
    const [viewer, setViewer] = useState<ViewerTarget | null>(null);
    const [flowOpen, setFlowOpen] = useState(false);
    const [replace, setReplace] = useState<{ files: string[]; folders: string[]; run: () => void } | null>(null);
    const [closeAsk, setCloseAsk] = useState(false);
    const [dragFiles, setDragFiles] = useState(false);
    const [dropRow, setDropRow] = useState<string | null>(null);
    const [showUploads, setShowUploads] = useState(true);
    const dragged = useRef<string[] | null>(null);
    const panelRef = useRef<HTMLDivElement>(null);
    const listRef = useRef<HTMLUListElement>(null);
    const filled = !!fill?.on;
    const fileInputRef = useRef<HTMLInputElement>(null);
    const folderInputRef = useRef<HTMLInputElement>(null);
    /** 「繼續」要選回當初那個檔案。/ "Continue" asks for the same local file again. */
    const continueInputRef = useRef<HTMLInputElement>(null);
    const continuing = useRef<UnfinishedUpload | null>(null);
    const [showUnfinished, setShowUnfinished] = useState(false);

    // 對話框裡只記名字，動手時才接上目前的資料夾：開著的時候不跟著終端機換資料夾；資料夾還是換了（送出去的列表剛回來）就關掉它，
    // 免得刪到另一個資料夾裡同名的檔案。/ Dialogs hold names and join them to the current folder when confirmed: while one is
    // open the terminal's folder is not followed, and if the folder changes anyway (a listing already on its way) the dialog
    // closes, so it never acts on a same-named file in another folder.
    const asking = !!(nameDlg || deleteNames || dest || chmodNames || detailsName || replace);
    const { state, actions, disconnect, reconnect } = useFileManager(serverId, username, accessToken, asking ? undefined : initialPath);
    const { connected, connecting, link, currentPath, setCurrentPath, listedPath, items, reading, shellType, error, setError } = state;
    const { refresh, handlePathSubmit, navigateTo, goUp, goHome } = actions;
    const ops = useFileOps(serverId, username, listedPath, refresh, link !== "closed");
    const [askedIn, setAskedIn] = useState(listedPath);
    if (askedIn !== listedPath) {
        setAskedIn(listedPath);
        setNameDlg(null);
        setDeleteNames(null);
        setDest(null);
        setChmodNames(null);
        setDetailsName(null);
        setReplace(null);
    }

    // 資料夾在前，其餘照後端的名稱排序。/ Folders first, then the backend's name order.
    // 帳上有的上傳暫存檔不列成檔案，改顯示在「沒傳完的上傳」。/ Recorded part files show as unfinished uploads instead.
    const sorted = useMemo(() => hideKnownParts(items, ops.unfinished).sort((a, b) => Number(isDir(b)) - Number(isDir(a))), [items, ops.unfinished]);
    const order = useMemo(() => sorted.map((i) => i.name), [sorted]);
    const byName = useMemo(() => new Map(sorted.map((i) => [i.name, i])), [sorted]);

    const here = selBox.path === listedPath;
    const sel = useMemo(() => (here ? pruneSelection(selBox.sel, order) : EMPTY_SELECTION), [here, selBox.sel, order]);
    const cursor = here && selBox.cursor && order.includes(selBox.cursor) ? selBox.cursor : null;
    const setSel = useCallback(
        (next: Selection | ((s: Selection) => Selection)) =>
            setSelBox((b) => {
                const cur = b.path === listedPath ? b.sel : EMPTY_SELECTION;
                return { path: listedPath, sel: typeof next === "function" ? next(cur) : next, cursor: b.path === listedPath ? b.cursor : null };
            }),
        [listedPath],
    );
    const setCursor = useCallback((c: string | null) => setSelBox((b) => ({ path: listedPath, sel: b.path === listedPath ? b.sel : EMPTY_SELECTION, cursor: c })), [listedPath]);

    const enabled = connected && link === "open";
    // 畫面上的帳號：裝置帳號，或區網主機上的 `login@主機`。/ The account as shown: the device's, or `login@host`.
    const shownAccount = lan ? `${lan.login}@${lan.address}` : username;
    const selected = sel.names;
    const pathOf = useCallback((name: string) => joinPath(listedPath, name), [listedPath]);

    const open = useCallback(
        (item: FileItem, edit = false) => {
            if (isDir(item)) {
                navigateTo(item.name);
                return;
            }
            const bytes = bytesOf(item);
            if (!edit && previewKind(item.name, bytes) === "download") {
                void ops.download([pathOf(item.name)]);
                return;
            }
            setViewer({ path: pathOf(item.name), name: item.name, bytes, edit });
        },
        [navigateTo, ops, pathOf],
    );

    const askDelete = (names: string[]) => names.length && setDeleteNames(names);
    const askRename = (name: string) => setNameDlg({ kind: "rename", initial: name });

    // ------------------------------------------------------------ uploads (button + drop)

    /** 這個資料夾現在有的名字（上傳前比對用）。/ The names in this folder now, for the check before an upload. */
    const present = useMemo(() => sorted.map((i) => ({ name: i.name, dir: isDir(i) })), [sorted]);
    const startUpload = useCallback(
        (items: LocalItem[], emptyDirs: string[] = []) => {
            if (!items.length && !emptyDirs.length) return;
            const windows = shellType === "powershell";
            const clashes = uploadClashes([...items.map((i) => i.rel || i.file.name), ...emptyDirs], present, windows);
            setShowUploads(true);
            // 比對的是這個資料夾，取代也只能在這個資料夾：讀拖進來的檔案時，面板可能已經換到別處。/ Checked against this folder, so
            // replaced in this folder: the panel may have moved on while the drop was being read.
            if (clashes.files.length || clashes.folders.length) setReplace({ ...clashes, run: () => void ops.enqueue(items, { mayReplace: mayReplace(clashes, windows), emptyDirs }) });
            else void ops.enqueue(items, { emptyDirs });
        },
        [present, ops, shellType],
    );

    /** 選回當初那個檔案就接著傳；要不要先問能不能取代看 `continueAsks`。/ The same local file picked again: carry on; whether to
     * ask about replacing first is up to `continueAsks`. */
    const continueUpload = (u: UnfinishedUpload, file: File) => {
        if (!sameLocalFile(file, u)) {
            showError(t("files.unfinished.different", { name: u.name }));
            return;
        }
        const go = (overwrite: boolean) => {
            setShowUploads(true);
            void ops.enqueue([{ file, rel: u.name }], { mayReplace: () => overwrite, target: u.target });
        };
        const files = continueAsks(u, present, shellType === "powershell");
        if (files.length) setReplace({ files, folders: [], run: () => go(true) });
        else go(u.overwrite);
    };

    // 拖進來的可以是資料夾：整個傳上去（裡面的資料夾照建）。/ Dropped folders upload whole.
    const onDropFiles = (e: React.DragEvent) => {
        const dropped = readDropped(e.dataTransfer);
        void ops.prepare(async (cancelled) => {
            const { items, emptyDirs } = await dropped;
            // 讀的時候按了取消或關閉就不傳了。/ Cancelled or closed while it was being read: upload nothing.
            if (!cancelled()) startUpload(items, emptyDirs);
        }).catch((err) => showError(t("files.err.network", { error: err instanceof Error ? err.message : String(err) })));
    };

    const hasFiles = (e: React.DragEvent) => Array.from(e.dataTransfer.types).includes("Files");
    const hasRows = (e: React.DragEvent) => Array.from(e.dataTransfer.types).includes(DND_TYPE);

    // ------------------------------------------------------------ keyboard

    const onKeyDown = (e: React.KeyboardEvent) => {
        const target = e.target as HTMLElement;
        // 列上的選單畫在別處，但它的按鍵照 React 的樹也會傳到這裡。/ The row's menu is drawn elsewhere, yet its keys bubble here through React's tree.
        if (e.defaultPrevented || !e.currentTarget.contains(target)) return;
        if (target.closest("input, textarea, [contenteditable=true]") && !target.closest("[data-row-check]")) return;
        onListKey(e);
    };
    /** 一個給列表的按鍵：做那個動作。/ A key meant for the list: do its action. */
    const onListKey = (e: KeyboardEvent | React.KeyboardEvent) => {
        const action = fileKeyAction(e);
        if (!action) return;
        // Esc 先取消選取，沒有選取才收回側邊（沒連上也可以）。/ Esc clears the selection first, then leaves the fill (offline too).
        if (action === "clear") {
            e.preventDefault();
            if (selected.length) setSel(EMPTY_SELECTION);
            else if (filled) fill?.set(false);
            return;
        }
        if (!enabled) return;
        const current = cursor ? byName.get(cursor) : undefined;
        const chosen = selected.length ? [...selected] : cursor ? [cursor] : [];
        e.preventDefault();
        switch (action) {
            case "open":
                if (current) open(current);
                break;
            case "up":
                goUp();
                break;
            case "rename": {
                const name = selected.length === 1 ? selected[0] : cursor;
                if (name) askRename(name);
                break;
            }
            case "delete":
                askDelete(chosen);
                break;
            case "selectAll":
                setSel(selectAll(order));
                break;
            case "next":
            case "prev": {
                const next = moveCursor(order, cursor, action === "next" ? 1 : -1);
                setCursor(next);
                listRef.current?.focus({ preventScroll: true });
                if (next && e.shiftKey) setSel((s) => selectRange(s.anchor ? s : selectOnly(cursor ?? next), order, next));
                if (next) document.getElementById(rowId(next))?.scrollIntoView({ block: "nearest" });
                break;
            }
        }
    };
    const rowId = (name: string) => `fm-${serverId}-${encodeURIComponent(name)}`;

    // 佔滿視窗時整頁都是檔案：按鍵不必先點到列表（空資料夾連列表都沒有）。/ Filling the window, the whole page is the files:
    // the keys work without clicking the list first (an empty folder has no list to click).
    const onListKeyRef = useRef(onListKey);
    useEffect(() => { onListKeyRef.current = onListKey; });
    useEffect(() => {
        if (!filled) return;
        // 焦點帶進來，按鍵和 Tab 才從這裡開始；正在對話框裡打字就別搶。/ Bring the focus in, so keys and Tab start here; not from a dialog being typed in.
        if (!overlayOpen() && !panelRef.current?.contains(document.activeElement)) panelRef.current?.focus({ preventScroll: true });
        const onKey = (e: KeyboardEvent) => {
            if (panelRef.current && keyIsForList(e, panelRef.current)) onListKeyRef.current(e);
        };
        document.addEventListener("keydown", onKey);
        return () => document.removeEventListener("keydown", onKey);
    }, [filled]);

    // ------------------------------------------------------------ rendering

    const summary = uploadSummary(ops.uploads);
    const uploadRows = uploadListRows(ops.uploads);
    // 這個視窗正在傳、或等著選取代的，已經在上傳清單裡，不再列成「沒傳完」。/ This window's own uploads are listed above already.
    const unfinished = useMemo(() => {
        const mine = new Set(ops.uploads.filter((j) => j.kept || j.state === "queued" || j.state === "uploading").map((j) => j.upload));
        return ops.unfinished.filter((u) => !mine.has(u.upload));
    }, [ops.uploads, ops.unfinished]);
    const folderInSelection = (names: string[]) => names.some((n) => { const i = byName.get(n); return !!i && isDir(i); });
    const chmodInitial = chmodNames?.length === 1 ? (() => { const i = byName.get(chmodNames[0]); return i ? parseMode(i.mode ?? "") ?? modeFromString(i.perm ?? i.permissions?.string) : null; })() : null;
    const dateFmt = useMemo(() => new Intl.DateTimeFormat(locale, { dateStyle: "short", timeStyle: "short" }), [locale]);

    /** 有檔案在上傳就先問（上傳不走這條連線，要另外停）。/ Ask first while files upload (uploads don't use this connection). */
    const uploadsRun = summary.active > 0 || ops.preparing;
    const askClose = () => (uploadsRun ? setCloseAsk(true) : closeConnection());
    const closeConnection = () => {
        ops.cancelUploads();
        disconnect();
    };

    // 關掉連線之後列表的鍵都沒作用，只剩 Esc。/ With the connection closed the list's keys do nothing; Esc still does.
    const hints = [...(link === "closed" ? [] : KEY_HINTS), ...(filled ? [EXIT_FILL_HINT] : [])];
    const keyHints = hints.map((h) => (
        <span key={h.keys} className="inline-flex items-center gap-1">
            <kbd className="rounded-sm border border-border bg-surface px-1 font-mono text-[0.7rem] text-foreground">{h.keys}</kbd>
            {t(h.label)}
        </span>
    ));

    const rowMenu = (item: FileItem) => {
        const dir = isDir(item);
        const kind = previewKind(item.name, bytesOf(item));
        return (
            <DropdownMenu>
                <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="icon" className="h-8 w-8 md:h-7 md:w-7 shrink-0" title={t("files.actions")} onClick={(e) => e.stopPropagation()} disabled={!enabled}>
                        <MoreHorizontal size={15} />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" onClick={(e) => e.stopPropagation()}>
                    {dir ? (
                        <DropdownMenuItem onSelect={() => open(item)}><Folder size={14} /> {t("files.open")}</DropdownMenuItem>
                    ) : kind !== "download" ? (
                        <DropdownMenuItem onSelect={() => open(item)}><Eye size={14} /> {t("files.preview")}</DropdownMenuItem>
                    ) : null}
                    {!dir && kind === "text" && <DropdownMenuItem onSelect={() => open(item, true)}><Pencil size={14} /> {t("common.edit")}</DropdownMenuItem>}
                    <DropdownMenuItem onSelect={() => void ops.download([pathOf(item.name)])}><Download size={14} /> {dir ? t("files.downloadZip") : t("files.download")}</DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onSelect={() => askRename(item.name)}><Pencil size={14} /> {t("files.rename.title")}</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setDest({ mode: "move", names: [item.name] })}><FolderInput size={14} /> {t("files.move.menu")}</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setDest({ mode: "copy", names: [item.name] })}><Copy size={14} /> {t("files.copy.menu")}</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setChmodNames([item.name])}><KeyRound size={14} /> {t("files.perm.title")}</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setDetailsName(item.name)}><Info size={14} /> {t("files.details.title")}</DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onSelect={() => askDelete([item.name])}><Trash2 size={14} /> {t("common.delete")}</DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>
        );
    };

    return (
        <div
            ref={panelRef}
            tabIndex={-1}
            className={cn("@container relative flex h-full flex-col bg-card text-card-foreground outline-none", !filled && "border-l border-border/50")}
            onDragEnter={(e) => { if (enabled && hasFiles(e)) { e.preventDefault(); setDragFiles(true); } }}
            onDragOver={(e) => { if (enabled && hasFiles(e)) { e.preventDefault(); e.dataTransfer.dropEffect = "copy"; } }}
            onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragFiles(false); }}
            onDrop={(e) => {
                if (!hasFiles(e)) return;
                e.preventDefault();
                setDragFiles(false);
                if (enabled) onDropFiles(e);
            }}
        >
            <div className="p-3 border-b border-border/50 flex flex-col gap-3 shrink-0">
                <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1">
                    <h2 className="min-w-0 text-sm flex flex-wrap items-center gap-x-2 gap-y-0.5">
                        <span className="inline-flex items-center gap-2"><Folder size={16} className="shrink-0 text-primary" />{t("files.title")}</span>
                        {fill && (fill.on || fill.ownAccount) && fill.accounts.length > 1 ? (
                            // 換帳號會換掉整塊面板，上傳中的就沒有地方可以看和取消了。/ Another account is another panel: running uploads would lose their list and Cancel.
                            <span className="inline-flex min-w-0 items-center gap-1 font-mono text-xs text-muted-foreground" title={uploadsRun ? t("files.fill.accountBusy", { account: username }) : undefined}>
                                <SelectBox value={username} onValueChange={fill.onAccount} disabled={uploadsRun} aria-label={t("files.fill.account")} className="h-7 w-auto max-w-48 font-mono text-xs" menuClassName="font-mono">
                                    {fill.accounts.map((a) => <option key={a} value={a}>{a}</option>)}
                                </SelectBox>
                                {deviceName && <span className="min-w-0 break-all">@{deviceName}</span>}
                            </span>
                        ) : (
                            <span className="min-w-0 break-all font-mono text-xs text-muted-foreground" title={t("files.asAccount", { account: shownAccount })}>
                                {shownAccount}{filled && deviceName ? `@${deviceName}` : ""}
                            </span>
                        )}
                    </h2>
                    <div className="ml-auto flex max-w-full flex-wrap items-center justify-end gap-1">
                        <div className={cn("w-2 h-2 rounded-full mx-1", connecting || link === "connecting" ? "bg-warning animate-pulse" : enabled ? "bg-success" : link === "closed" ? "bg-muted-foreground/50" : "bg-destructive")} title={enabled ? t("common.connected") : t("common.disconnected")} />
                        <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => setFlowOpen(true)} title={t("files.flow.button")} aria-label={t("files.flow.button")}>
                            {ops.busy ? <Loader2 size={14} className="animate-spin" /> : <Info size={14} />}
                        </Button>
                        <RefreshButton variant="ghost" size="icon" className="h-7 w-7" iconSize={14} onRefresh={() => { void ops.loadUnfinished(); return refresh(); }} busy={!!reading} failed={!!error} disabled={!enabled} title={t("files.refresh")} aria-label={t("files.refresh")} />
                        {/* 佔滿視窗時這兩顆帶文字：它們是離開這個畫面的路。/ Labelled while filling the window: they are the ways out. */}
                        {fill && (filled ? (
                            <Button variant="outline" size="sm" className="h-8 gap-1.5 text-xs" onClick={() => fill.set(false)}>
                                <PanelRight size={14} /> {t("files.fill.exit")}
                            </Button>
                        ) : (
                            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => fill.set(true)} title={t("files.fill.enter")} aria-label={t("files.fill.enter")}>
                                <Maximize2 size={14} />
                            </Button>
                        ))}
                        {!lan && link !== "closed" && (filled ? (
                            <Button variant="outline" size="sm" className="h-8 gap-1.5 text-xs" onClick={askClose}>
                                <Unplug size={14} /> {t("files.close.button")}
                            </Button>
                        ) : (
                            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={askClose} title={t("files.close.button")} aria-label={t("files.close.button")}>
                                <Unplug size={14} />
                            </Button>
                        ))}
                    </div>
                </div>

                {/* 夠寬就一列：路徑佔滿，按鈕在右邊。/ One row when wide: the path takes the room, the buttons sit at its right. */}
                <div className="flex flex-col gap-3 @4xl:flex-row">
                <form onSubmit={handlePathSubmit} className="flex gap-2 @4xl:min-w-0 @4xl:flex-1">
                    <Button type="button" variant="outline" size="icon" className="h-9 md:h-8 w-9 md:w-8 shrink-0" onClick={goHome} disabled={!enabled} title={t("files.home")}>
                        <Home size={14} />
                    </Button>
                    <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        className={cn("h-9 md:h-8 w-9 md:w-8 shrink-0", dropRow === ".." && "ring-2 ring-primary")}
                        onClick={goUp}
                        disabled={!enabled || !parentPath(listedPath)}
                        title={t("files.goUp")}
                        onDragOver={(e) => { if (hasRows(e) && parentPath(listedPath)) { e.preventDefault(); setDropRow(".."); } }}
                        onDragLeave={() => setDropRow(null)}
                        onDrop={(e) => {
                            const up = parentPath(listedPath);
                            setDropRow(null);
                            if (!hasRows(e) || !up || !dragged.current) return;
                            e.preventDefault();
                            void ops.move(dragged.current, up);
                        }}
                    >
                        <CornerLeftUp size={14} />
                    </Button>
                    <Input
                        value={currentPath}
                        onChange={(e) => setCurrentPath(e.target.value)}
                        onKeyDown={(e) => {
                            if (e.key !== "Escape" || e.nativeEvent.isComposing) return;
                            setCurrentPath(listedPath);
                            e.currentTarget.blur();
                        }}
                        className="h-9 md:h-8 text-xs font-mono"
                        placeholder={t("files.pathPlaceholder")}
                        disabled={!enabled}
                        spellCheck={false}
                    />
                </form>

                {selected.length > 0 ? (
                    <div className="flex items-center gap-1 @4xl:h-8 @4xl:min-w-88 @4xl:py-0 rounded-md border border-primary/30 bg-primary/5 px-1.5 py-1" role="toolbar" aria-label={t("files.bulk")}>
                        <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => setSel(EMPTY_SELECTION)} title={t("files.clearSelection")}><X size={14} /></Button>
                        <span className="min-w-0 flex-1 truncate text-xs text-foreground">{t("files.selected", { count: selected.length })}</span>
                        <Button variant="ghost" size="icon" className="h-7 w-7" disabled={!enabled} onClick={() => void ops.download(selected.map(pathOf))} title={selected.length > 1 ? t("files.downloadZip") : t("files.download")}><Download size={14} /></Button>
                        <Button variant="ghost" size="icon" className="h-7 w-7" disabled={!enabled} onClick={() => setDest({ mode: "move", names: [...selected] })} title={t("files.move.menu")}><FolderInput size={14} /></Button>
                        <Button variant="ghost" size="icon" className="h-7 w-7" disabled={!enabled} onClick={() => setDest({ mode: "copy", names: [...selected] })} title={t("files.copy.menu")}><Copy size={14} /></Button>
                        <Button variant="ghost" size="icon" className="h-7 w-7" disabled={!enabled} onClick={() => setChmodNames([...selected])} title={t("files.perm.title")}><KeyRound size={14} /></Button>
                        <Button variant="ghost" size="icon" className="h-7 w-7 text-destructive hover:text-destructive" disabled={!enabled} onClick={() => askDelete([...selected])} title={t("common.delete")}><Trash2 size={14} /></Button>
                    </div>
                ) : (
                    <div className="flex flex-wrap gap-2 @4xl:flex-nowrap">
                        <input type="file" multiple ref={fileInputRef} onChange={(e) => { startUpload(Array.from(e.target.files ?? []).map((file) => ({ file, rel: file.name }))); e.target.value = ""; }} className="hidden" />
                        <input
                            type="file"
                            multiple
                            ref={folderInputRef}
                            {...{ webkitdirectory: "" }}
                            onChange={(e) => { startUpload(Array.from(e.target.files ?? []).map((file) => ({ file, rel: file.webkitRelativePath || file.name }))); e.target.value = ""; }}
                            className="hidden"
                        />
                        {/* 上傳 + 上傳資料夾接在一起（分割按鈕），不會跟「新資料夾」搞混。/ Upload and upload-a-folder as one split button. */}
                        <div className="flex min-w-fit flex-1">
                            <Button size="sm" className="flex-1 rounded-r-none text-xs h-9 md:h-8 gap-2" onClick={() => fileInputRef.current?.click()} disabled={!enabled}>
                                <Upload size={14} className="@max-xs:hidden" /> {t("files.uploadFile")}
                            </Button>
                            <Button size="sm" className="h-9 md:h-8 rounded-l-none border-l border-primary-foreground/25 px-2.5" onClick={() => folderInputRef.current?.click()} disabled={!enabled} title={t("files.uploadFolder")} aria-label={t("files.uploadFolder")}>
                                <FolderUp size={14} />
                            </Button>
                        </div>
                        <Button size="sm" variant="outline" className="h-9 md:h-8 gap-1.5 text-xs" onClick={() => setNameDlg({ kind: "mkdir", initial: "" })} disabled={!enabled} title={t("files.new.folder")} aria-label={t("files.new.folder")}>
                            <FolderPlus size={14} /> <span className="hidden @sm:inline">{t("files.new.folderShort")}</span>
                        </Button>
                        <Button size="sm" variant="outline" className="h-9 md:h-8 gap-1.5 text-xs" onClick={() => setNameDlg({ kind: "touch", initial: "" })} disabled={!enabled} title={t("files.new.file")} aria-label={t("files.new.file")}>
                            <FilePlus2 size={14} /> <span className="hidden @sm:inline">{t("files.new.fileShort")}</span>
                        </Button>
                    </div>
                )}
                </div>

                {ops.uploads.length > 0 && link !== "closed" && (
                    <div className="rounded-md border border-border bg-surface text-xs">
                        <div className="flex items-center gap-2 px-2 py-1.5">
                            <button type="button" className="min-w-0 flex-1 truncate text-left text-foreground" onClick={() => setShowUploads((v) => !v)} aria-expanded={showUploads}>
                                {summary.active ? t("files.upload.progress", { done: summary.done, total: summary.total, percent: summary.percent }) : t("files.upload.finished", { done: summary.done, total: summary.total })}
                            </button>
                            {summary.active > 0 ? (
                                <button type="button" className="shrink-0 text-muted-foreground hover:text-destructive" onClick={() => ops.cancelUploads()}>{t("files.upload.cancelAll")}</button>
                            ) : (
                                <button type="button" className="text-muted-foreground hover:text-foreground" onClick={ops.clearUploads} title={t("common.dismiss")}><X size={13} /></button>
                            )}
                        </div>
                        <div className="h-1 bg-muted"><div className="h-1 bg-primary transition-[width]" style={{ width: `${summary.percent}%` }} /></div>
                        {/* 跑完了而且都成功就只留一行摘要。/ Once all finished fine, keep only the summary line. */}
                        {showUploads && (summary.active > 0 || summary.failed > 0) && (
                            <ul className="divide-y divide-border">
                                {uploadRows.shown.map((j) => (
                                    <li key={j.id} className="flex items-center gap-2 px-2 py-1">
                                        {j.kept ? <TriangleAlert size={12} className="shrink-0 text-warning" /> : j.state === "done" ? <CheckCircle2 size={12} className="shrink-0 text-success" /> : j.state === "failed" ? <XCircle size={12} className="shrink-0 text-destructive" /> : j.state === "uploading" ? <Loader2 size={12} className="shrink-0 animate-spin text-primary" /> : <Upload size={12} className="shrink-0 text-muted-foreground" />}
                                        <span className="min-w-0 flex-1 truncate font-mono" title={j.error ? `${j.name}: ${j.error}` : j.name}>{j.name}</span>
                                        <span className={cn("shrink-0 tabular-nums", j.state === "failed" && !j.kept ? "text-destructive" : j.retry || j.waitingOther || j.kept ? "text-warning" : "text-muted-foreground")}>
                                            {j.kept
                                                ? t("files.upload.waiting")
                                                : j.state === "failed"
                                                ? t("files.upload.failed")
                                                : j.state === "queued"
                                                  ? t("files.upload.queued")
                                                  : j.waitingOther
                                                    ? t("files.upload.waitingOther")
                                                    : j.retry
                                                    ? t("files.upload.retrying", { attempt: j.retry })
                                                    : j.resumedFrom && j.state === "uploading" && j.size
                                                      ? t("files.upload.resumed", { percent: Math.round((Math.min(j.loaded, j.size) / j.size) * 100) })
                                                    : j.size
                                                      ? `${Math.round((Math.min(j.loaded, j.size) / j.size) * 100)}%`
                                                      : "100%"}
                                        </span>
                                        {j.kept && (
                                            <>
                                                <button type="button" className="shrink-0 text-primary hover:underline" onClick={() => ops.replaceKept(j.id)}>{t("files.replace.action")}</button>
                                                <button type="button" className="shrink-0 text-muted-foreground hover:text-destructive" onClick={() => ops.discardKept(j.id)}>{t("files.unfinished.discard")}</button>
                                            </>
                                        )}
                                        {(j.state === "queued" || j.state === "uploading") && (
                                            <button type="button" className="shrink-0 text-muted-foreground hover:text-destructive" onClick={() => ops.cancelUploads([j.id])} title={t("files.upload.cancel")} aria-label={t("files.upload.cancel")}>
                                                <X size={12} />
                                            </button>
                                        )}
                                    </li>
                                ))}
                                {uploadRows.waiting > 0 && <li className="px-2 py-1 text-muted-foreground">{t("files.upload.moreWaiting", { count: uploadRows.waiting })}</li>}
                            </ul>
                        )}
                    </div>
                )}

                {/* 沒傳完的上傳（Telepy 在裝置上記下的暫存檔）。/ Unfinished uploads (Telepy's recorded part files). */}
                {unfinished.length > 0 && link !== "closed" && (
                    <div className="rounded-md border border-border bg-surface text-xs">
                        <input
                            type="file"
                            ref={continueInputRef}
                            className="hidden"
                            onChange={(e) => {
                                const file = e.target.files?.[0];
                                const u = continuing.current;
                                e.target.value = "";
                                continuing.current = null;
                                if (file && u) continueUpload(u, file);
                            }}
                        />
                        <button type="button" className="flex w-full items-center gap-2 px-2 py-1.5 text-left text-foreground" onClick={() => setShowUnfinished((v) => !v)} aria-expanded={showUnfinished}>
                            <Upload size={12} className="shrink-0 text-warning" />
                            <span className="min-w-0 flex-1 truncate">{t("files.unfinished.title", { count: unfinished.length })}</span>
                            <span className="shrink-0 text-muted-foreground">{showUnfinished ? t("files.unfinished.hide") : t("files.unfinished.show")}</span>
                        </button>
                        {showUnfinished && (
                            <>
                                <p className="border-t border-border px-2 py-1.5 text-muted-foreground">{t("files.unfinished.note")}</p>
                                <ul className="divide-y divide-border border-t border-border">
                                    {unfinished.map((u) => (
                                        <li key={u.upload} className="flex flex-wrap items-center gap-x-2 gap-y-0.5 px-2 py-1">
                                            <span className="min-w-0 flex-1 truncate font-mono" title={u.target}>{u.name}</span>
                                            <span className="shrink-0 tabular-nums text-muted-foreground">{formatBytes(u.received)} / {formatBytes(u.total)}</span>
                                            <span className="basis-full text-muted-foreground">
                                                {[
                                                    u.mine ? null : t("files.unfinished.by", { name: u.by ?? "?" }),
                                                    u.active ? t("files.unfinished.active") : t("files.unfinished.removedIn", { hours: hoursLeft(u.removed_in) }),
                                                ].filter(Boolean).join(" · ")}
                                            </span>
                                            {u.mine && !u.active && u.local_name && (
                                                <button
                                                    type="button"
                                                    className="text-primary hover:underline"
                                                    onClick={() => {
                                                        continuing.current = u;
                                                        continueInputRef.current?.click();
                                                    }}
                                                    title={t("files.unfinished.continueHint")}
                                                >
                                                    {t("files.unfinished.continue")}
                                                </button>
                                            )}
                                            {u.can_discard && !u.active && (
                                                <button type="button" className="text-muted-foreground hover:text-destructive" onClick={() => void ops.discardUnfinished(u)}>
                                                    {t("files.unfinished.discard")}
                                                </button>
                                            )}
                                        </li>
                                    ))}
                                </ul>
                            </>
                        )}
                    </div>
                )}
            </div>

            {/* 資料夾讀得久：說在讀哪一個、多久了；可以先開別的（只有最後要的那個算）。/ A folder that takes long: which one is being
                read and for how long; another may be opened meanwhile (only the last one asked for counts). */}
            {reading && (
                <WaitLine since={reading.since} hint={t("files.reading.hint")} className="shrink-0 border-b border-border/50 bg-surface px-3 py-2">
                    {tn("files.reading.what", { path: <span className="break-all font-mono">{reading.path}</span> })}
                </WaitLine>
            )}
            {/* 沒有對話框在說的工作（關掉了還在做的、用拖曳搬的）：做到哪在這裡說。/ Work that no dialog tells about (it was closed and the work goes on, or
                something was dragged): how far it is, said here. */}
            <div className="shrink-0">
                {CHANGES.map((what) => (
                    <ServerWait key={what} what={what} wait={deleteNames || dest || chmodNames ? null : latest(ops.working, what)} brief className="border-b border-border/50 bg-surface px-3 py-2" />
                ))}
            </div>

            <div className="flex-1 overflow-y-auto min-h-0 bg-background">
                {reading && items.length === 0 ? (
                    <div className="flex justify-center p-8">
                        <RefreshCw className="animate-spin text-muted-foreground" size={24} />
                    </div>
                ) : !enabled && !connecting && link !== "connecting" ? (
                    <div className="flex flex-col items-center justify-center px-3 py-8 gap-3">
                        <div className={cn("p-3 rounded-full", link === "closed" ? "bg-muted" : "bg-destructive/10")}>
                            {link === "closed" ? <Unplug size={24} className="text-muted-foreground" /> : <WifiOff size={24} className="text-destructive" />}
                        </div>
                        <p className="text-sm text-foreground">{t(lostText(link).title)}</p>
                        <p className="text-xs text-muted-foreground text-center">{t(lostText(link).hint)}</p>
                        <div className="flex flex-wrap justify-center gap-2">
                            {link === "lanGone" && lan ? (
                                <Button variant="outline" size="sm" onClick={lan.onReopen} className="gap-1.5 text-xs mt-1">
                                    <RefreshCw size={13} /> {t("files.lanReopen")}
                                </Button>
                            ) : (
                                <Button variant="outline" size="sm" onClick={reconnect} className="gap-1.5 text-xs mt-1">
                                    <RefreshCw size={13} /> {t("common.reconnect")}
                                </Button>
                            )}
                            <Button variant="ghost" size="sm" onClick={() => setFlowOpen(true)} className="gap-1.5 text-xs mt-1">
                                <Info size={13} /> {t("files.flow.button")}
                            </Button>
                            {fill?.on && (
                                <Button variant="ghost" size="sm" onClick={fill.onBackToList} className="gap-1.5 text-xs mt-1">
                                    <List size={13} /> {t("terminal.returnToList")}
                                </Button>
                            )}
                        </div>
                    </div>
                ) : (
                    <>
                        {error && (
                            <div className="p-3">
                                <div className="flex items-start gap-2 p-3 rounded-lg bg-destructive/10 border border-destructive/20 text-sm">
                                    <WifiOff size={14} className="text-destructive shrink-0 mt-0.5" />
                                    <p className="flex-1 min-w-0 text-xs text-destructive break-words">{error}</p>
                                    <button onClick={() => setError(null)} className="text-destructive/60 hover:text-destructive shrink-0" title={t("common.dismiss")}>
                                        <X size={14} />
                                    </button>
                                </div>
                            </div>
                        )}
                        {items.length === 0 && !error ? (
                            <div className="p-8 text-center text-muted-foreground text-sm">
                                {t("files.emptyDirectory")}
                                {enabled && <p className="mt-1 text-xs">{t("files.drop.hint")}</p>}
                            </div>
                        ) : (
                            <>
                            {/* 欄名：四欄都看得到的寬度才有。/ Column names, only where all four columns show. */}
                            <div className="sticky top-0 z-10 hidden items-center gap-2 border-b border-border/50 bg-background px-2 py-1.5 text-xs text-muted-foreground @lg:flex" aria-hidden>
                                <span className="min-w-0 flex-1 pl-12">{t("files.name")}</span>
                                <span className="w-24 shrink-0">{t("files.details.permissions")}</span>
                                <span className="w-40 shrink-0 text-right">{t("files.details.modified")}</span>
                                <span className="w-16 shrink-0 text-right">{t("files.details.size")}</span>
                                <span className="w-7 shrink-0" />
                            </div>
                            <ul
                                ref={listRef}
                                className="divide-y divide-border/50 outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset"
                                tabIndex={0}
                                role="listbox"
                                aria-multiselectable
                                aria-label={t("files.title")}
                                aria-activedescendant={cursor ? rowId(cursor) : undefined}
                                onKeyDown={onKeyDown}
                            >
                                {sorted.map((item) => {
                                    const dir = isDir(item);
                                    const checked = isSelected(sel, item.name);
                                    const mtime = typeof item.mtime === "number" ? dateFmt.format(new Date(item.mtime * 1000)) : item.date;
                                    return (
                                        <li
                                            key={item.name}
                                            id={rowId(item.name)}
                                            role="option"
                                            aria-selected={checked}
                                            draggable={enabled}
                                            onDragStart={(e) => {
                                                const names = checked ? [...selected] : [item.name];
                                                dragged.current = names;
                                                e.dataTransfer.setData(DND_TYPE, JSON.stringify(names));
                                                e.dataTransfer.effectAllowed = "move";
                                            }}
                                            onDragEnd={() => { dragged.current = null; setDropRow(null); }}
                                            onDragOver={(e) => {
                                                if (!dir || !hasRows(e) || dragged.current?.includes(item.name)) return;
                                                e.preventDefault();
                                                e.dataTransfer.dropEffect = "move";
                                                setDropRow(item.name);
                                            }}
                                            onDragLeave={() => setDropRow((r) => (r === item.name ? null : r))}
                                            onDrop={(e) => {
                                                if (!dir || !hasRows(e) || !dragged.current) return;
                                                e.preventDefault();
                                                e.stopPropagation();
                                                setDropRow(null);
                                                void ops.move(dragged.current, pathOf(item.name));
                                            }}
                                            onClick={(e) => {
                                                setCursor(item.name);
                                                if (e.shiftKey) setSel((s) => selectRange(s, order, item.name));
                                                else if (e.ctrlKey || e.metaKey) setSel((s) => toggleSelection(s, item.name));
                                                else if (enabled) open(item);
                                            }}
                                            className={cn(
                                                "group flex cursor-pointer scroll-mt-9 items-center gap-2 px-2 py-2.5 md:py-1.5 text-sm transition-colors",
                                                checked ? "bg-primary/8" : "hover:bg-muted/50",
                                                cursor === item.name && "ring-1 ring-inset ring-primary/40",
                                                dropRow === item.name && "bg-primary/15 ring-2 ring-inset ring-primary",
                                            )}
                                        >
                                            <input
                                                type="checkbox"
                                                data-row-check
                                                className={cn("size-4 shrink-0 accent-(--primary) transition-opacity", checked || selected.length ? "opacity-100" : "opacity-100 md:opacity-0 md:group-hover:opacity-100 focus-visible:opacity-100")}
                                                checked={checked}
                                                onClick={(e) => e.stopPropagation()}
                                                onChange={() => { setCursor(item.name); setSel((s) => toggleSelection(s, item.name)); }}
                                                aria-label={t("files.select", { name: item.name })}
                                                tabIndex={-1}
                                            />
                                            <span className="shrink-0"><FileIcon item={item} /></span>
                                            <span className={cn("min-w-0 flex-1 truncate", dir && "text-foreground")} title={item.name}>
                                                {item.name}
                                                {item.link && <Link2 size={11} className="ml-1 inline-block align-[-1px] text-muted-foreground" aria-label={t("files.type.symlink")} />}
                                            </span>
                                            {item.perm && <span className="hidden @md:block w-24 shrink-0 font-mono text-xs text-muted-foreground">{item.perm}</span>}
                                            {mtime && <span className="hidden @lg:block shrink-0 w-40 whitespace-nowrap text-right text-xs text-muted-foreground tabular-nums">{mtime}</span>}
                                            <span className="hidden @xs:block w-16 shrink-0 text-right text-xs text-muted-foreground tabular-nums">{dir ? "" : sizeText(item)}</span>
                                            {rowMenu(item)}
                                        </li>
                                    );
                                })}
                            </ul>
                            </>
                        )}
                    </>
                )}
            </div>

            {/* 鍵盤提示：寬的時候直接列出，窄的時候收在一個按鈕裡（不占列表的高度）。在側欄時只給接了滑鼠或觸控板的裝置；佔滿視窗時
                一律有（只接鍵盤的平板偵測不到）。/ Keyboard hint: inline when wide, behind one button when narrow (keeps the list tall).
                At the side only with a mouse or trackpad attached; always while filled (a tablet with just a keyboard can't be told). */}
            <div className={cn("shrink-0", !hints.length ? "hidden" : filled ? "flex" : "hidden any-pointer-fine:flex", "items-center border-t border-border/50 px-3 py-1.5 text-xs text-muted-foreground")}>
                <div className="hidden @md:flex flex-wrap items-center gap-x-3 gap-y-1" aria-label={t("files.key.title")}>{keyHints}</div>
                <Popover>
                    <PopoverTrigger asChild>
                        <button type="button" className="inline-flex items-center gap-1.5 hover:text-foreground @md:hidden">
                            <Keyboard size={13} aria-hidden /> {t("files.key.title")}
                        </button>
                    </PopoverTrigger>
                    <PopoverContent align="start" side="top" className="w-auto p-3">
                        <div className="grid gap-1.5 text-xs text-muted-foreground">{keyHints}</div>
                    </PopoverContent>
                </Popover>
            </div>

            {dragFiles && (
                <div className="pointer-events-none absolute inset-2 z-20 grid place-items-center rounded-lg border-2 border-dashed border-primary bg-card/90">
                    <div className="flex flex-col items-center gap-2 px-4 text-center text-sm text-foreground">
                        <Upload size={22} className="text-primary" />
                        {t("files.drop.here")}
                        <span className="max-w-full truncate font-mono text-xs text-muted-foreground">{shownAccount}:{listedPath}</span>
                    </div>
                </div>
            )}

            <ConfirmDialog
                isOpen={closeAsk}
                onClose={() => setCloseAsk(false)}
                onConfirm={closeConnection}
                title={t("files.close.uploadsTitle")}
                message={summary.active > 0 ? t("files.close.uploadsBody", { count: summary.active }) : t("files.close.preparingBody")}
                confirmText={t("files.close.uploadsConfirm")}
                isDestructive
            />
            <NameDialog
                kind={nameDlg?.kind ?? null}
                initial={nameDlg?.initial ?? ""}
                taken={order}
                onClose={() => setNameDlg(null)}
                onSubmit={async (name) => {
                    if (!nameDlg) return false;
                    if (nameDlg.kind === "mkdir") return ops.mkdir(name);
                    if (nameDlg.kind === "touch") {
                        const ok = await ops.touch(name);
                        if (ok) setViewer({ path: pathOf(name), name, bytes: 0, edit: true });
                        return ok;
                    }
                    return ops.rename(nameDlg.initial, name);
                }}
            />
            <DeleteDialog names={deleteNames} onClose={() => setDeleteNames(null)} count={ops.countDelete} onConfirm={ops.remove} working={ops.working} />
            <DestinationDialog
                moving={dest}
                initial={listedPath}
                onClose={() => setDest(null)}
                onSubmit={({ mode, names }, to) => (mode === "copy" ? ops.copy(names, to) : ops.move(names, to))}
                working={ops.working}
            />
            <ChmodDialog
                names={chmodNames}
                initialMode={chmodInitial}
                hasFolder={folderInSelection}
                onClose={() => setChmodNames(null)}
                onSubmit={(mode, recursive) => ops.chmod(chmodNames ?? [], mode, recursive)}
                working={ops.working}
            />
            <DetailsDialog name={detailsName} account={shownAccount} load={ops.stat} onClose={() => setDetailsName(null)} />
            <FileViewerDialog target={viewer} ops={ops} onClose={() => setViewer(null)} onSaved={refresh} />
            <FileFlowDialog
                isOpen={flowOpen}
                onClose={() => setFlowOpen(false)}
                ctx={{ link, busy: ops.busy ?? (reading ? { kind: "listing" } : null), account: lan ? lan.account : username, deviceName: deviceName || t("files.flow.device"), path: listedPath, shell: shellType, lan }}
            />
            <ConfirmDialog
                isOpen={!!replace}
                onClose={() => setReplace(null)}
                onConfirm={() => replace?.run()}
                title={replace?.folders.length ? t("files.replace.titleFolders") : t("files.replace.title", { count: replace?.files.length ?? 0 })}
                message={
                    <span className="flex flex-col gap-1.5">
                        {!!replace?.files.length && <span>{t("files.replace.body", { names: firstNames(replace.files) })}</span>}
                        {!!replace?.folders.length && <span>{t("files.replace.bodyFolders", { names: firstNames(replace.folders) })}</span>}
                    </span>
                }
                confirmText={t("files.replace.action")}
                isDestructive
            />
        </div>
    );
}
