/**
 * 檔案管理面板的連線與列表：WebSocket 只負責列目錄與 shell 偵測；檔案操作與上傳下載走 REST（見 useFileOps）。
 * File manager connection + listing: the WebSocket lists folders and detects the shell; operations, uploads and
 * downloads go through REST (see useFileOps).
 * - 連線生命週期（認證、退避重連、心跳）由共用的 ReconnectingSocket 處理；關閉碼變成 `link`（離線 / 要 step-up…），
 *   info 視覺說明用它標出卡在哪一段。
 *   使用者也可以自己關掉（`disconnect` → `link: "closed"`），直到他按重新連線。
 *   The shared ReconnectingSocket handles the lifecycle; the person can close it too (`disconnect` → `closed`); close codes become `link` (offline / step-up …) for the diagram.
 */
import { useState, useEffect, useRef, useCallback } from "react";
import { ReconnectingSocket } from "@/lib/reconnectingSocket";
import { FileItem } from "@/types/tunnel";
import { useI18n } from "@/lib/i18n";
import { fileErrorKey, linkFromClose, parentPath, readyAfter, STICKY_LINKS, type FileLink } from "@/lib/fileManager";

/**
 * 每個（隧道, 帳號）上次看的目錄：面板收起來就卸載、斷線，再打開回到同一個目錄。
 * Last directory per (tunnel, account): closing the panel unmounts it, reopening returns there.
 */
const lastPaths = new Map<string, string>();

export function useFileManager(serverId: string, username: string, accessToken: string, initialPath?: string) {
    const { t } = useI18n();
    const [connected, setConnected] = useState(false);
    const [connecting, setConnecting] = useState(true);
    const [link, setLink] = useState<FileLink>("connecting");
    const [currentPath, setCurrentPath] = useState("~/");
    /** 上一次列成功的目錄（輸入框可以被改，操作用這個）。/ The last listed folder (the input may be edited). */
    const [listedPath, setListedPath] = useState("~/");
    const [items, setItems] = useState<FileItem[]>([]);
    /** 正在讀的資料夾（最後要的那個），與什麼時候開始的。/ The folder being read (the last one asked for), and since when. */
    const [reading, setReading] = useState<{ path: string; since: number } | null>(null);
    const [shellType, setShellType] = useState<"unix" | "powershell">("unix");
    const [error, setError] = useState<string | null>(null);

    const socketRef = useRef<ReconnectingSocket | null>(null);

    // 語言切換不該讓 WebSocket 重連;t 走 ref,只在訊息真的送達時才取用最新翻譯。
    // A language switch shouldn't reconnect the WebSocket; read t via a ref at message time instead.
    const tRef = useRef(t);
    useEffect(() => { tRef.current = t; }, [t]);

    /**
     * 要過幾次、回答到第幾次。只有最後那次的回答算：上一個資料夾列完的那一刻又點了別的，它的回答已經在路上，不能把畫面拉回去。
     * How many times a folder was asked for, and up to which one it was answered. Only the last one's answer counts: when another folder is
     * opened just as one is done, that answer is already on its way and must not pull the view back.
     */
    const asked = useRef(0);
    const answered = useRef(0);
    const loadDirectory = useCallback((path: string) => {
        const s = socketRef.current;
        if (!s || !s.isOpen) return;
        asked.current += 1;
        setReading({ path: path || currentPath, since: Date.now() });
        s.send(JSON.stringify({ action: "list_files", id: asked.current, payload: { path: path || currentPath } }));
    }, [currentPath]);

    /** 上一次跟著終端機去的目錄（同一個目錄只跟一次，重新連線才會回到你自己的位置）。/ The synced path followed last. */
    const followed = useRef<string | undefined>(undefined);

    const loadDirectoryRef = useRef(loadDirectory);
    useEffect(() => { loadDirectoryRef.current = loadDirectory; }, [loadDirectory]);

    // WebSocket 連線：交由共用 ReconnectingSocket（第一則訊息帶 token 認證 + 退避重連 + 心跳）。
    useEffect(() => {
        if (!serverId || !username || !accessToken) return;
        setConnecting(true);
        setLink("connecting");
        const pathKey = `${serverId}\u0000${username}`;

        const socket = new ReconnectingSocket({
            path: "/ws/filemanager/",
            authFields: () => ({ server_id: serverId, username }),
            heartbeat: true,
            answerAwaited: () => asked.current !== answered.current,
            // 第一次列目錄有回覆（成功或一般錯誤）才算連上（`readyAfter`）：裝置不回答時（4019）照退避等，說明一直留著；
            // 偵測失敗也離開「連線中」，看得到錯誤、可以重新整理。/ Connected after the first listing reply (`readyAfter`):
            // a device that does not answer (4019) backs off with its explanation kept; a failed detection leaves
            // "connecting" too, showing the error with refresh available.
            waitForReady: true,
            onStatus: (c) => {
                setConnected(c);
                setConnecting(false);
                if (c) setError(null);
            },
            onPhase: (p) => {
                setLink((prev) => {
                    if (p.state === "open") return "open";
                    if (p.state === "connecting") return STICKY_LINKS.includes(prev) ? prev : "connecting";
                    // 離線 / 沒回答 / 要 step-up / 區網 session 關了的時候，重試或停止都維持那個說明。/ Keep that story while retrying or stopped.
                    if (STICKY_LINKS.includes(prev) || prev === "lanGone") return prev;
                    return p.state === "retrying" ? "retrying" : "stopped";
                });
            },
            // 一次不正常的斷線（1006）不蓋掉「裝置離線 / 沒回答 / 要 step-up」的說明。/ A stray 1006 keeps that story.
            onClose: (code) => {
                // 沒人會回答這一次了；連回來會再要一次。/ Nobody answers this one any more; reconnecting asks again.
                answered.current = asked.current;
                setReading(null);
                setLink((prev) => {
                    const next = linkFromClose(code);
                    return next === "retrying" && STICKY_LINKS.includes(prev) ? prev : next;
                });
            },
            onOpen: (s) => {
                s.send(JSON.stringify({ action: "shell_detect" }));
            },
            onMessage: (data) => {
                try {
                    const parsed = JSON.parse(data);
                    const action = parsed.action;
                    const d = parsed.data || {};
                    // 先標「連上」（它會清掉錯誤），下面再放這則的錯誤。/ Ready first (it clears the error), then this reply's error.
                    if (readyAfter(action, d)) socketRef.current?.ready();
                    if (typeof parsed.id === "number" && parsed.id !== asked.current) return;
                    if (action === "list_files" || action === "error") answered.current = asked.current;

                    if (action === "shell_detect" && d.status === "success") {
                        setShellType(d.shell);
                        const startPath = lastPaths.get(pathKey) ?? (d.shell === "powershell" ? "C:\\" : "~/");
                        setCurrentPath(startPath);
                        loadDirectoryRef.current(startPath);
                    } else if (action === "list_files") {
                        if (d.status === "success") {
                            setItems(d.files || []);
                            setCurrentPath(d.path);
                            setListedPath(d.path);
                            if (typeof d.path === "string") lastPaths.set(pathKey, d.path);
                            setError(null);
                        } else {
                            setError(d.error || tRef.current("files.listFailed"));
                        }
                        setReading(null);
                    } else if (action === "error") {
                        // 有代碼就用翻譯（例如 `device_not_answering`），否則後端的原文。/ A code gets its translation, else the backend text.
                        const key = fileErrorKey(d.code);
                        setError(key ? tRef.current(key) : d.message || tRef.current("files.genericError"));
                        setReading(null);
                    }
                } catch (e) {
                    console.error("Error parsing WS message", e);
                }
            },
        });
        socketRef.current = socket;
        socket.start();

        return () => {
            socket.close();
            socketRef.current = null;
        };
    }, [serverId, username, accessToken]);

    useEffect(() => {
        // 自己關掉的期間終端機去了哪裡不算：重新連線要回到關掉時的資料夾。
        // Where the terminal went while the person had the connection closed does not count: reconnecting returns to their folder.
        if (link === "closed") followed.current = initialPath;
        if (!connected || !initialPath || initialPath === followed.current) return;
        followed.current = initialPath;
        if (initialPath !== currentPath) {
            setCurrentPath(initialPath);
            loadDirectory(initialPath);
        }
        // 只在終端機那邊同步了新路徑時跳過去；斷線重連不算（會把你從正在看的資料夾拉走）。
        // Only follow a newly synced path from the terminal; a reconnect is not one (it would pull you out of your folder).
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [initialPath, connected, link]);

    const handlePathSubmit = (e: React.FormEvent) => {
        e.preventDefault();
        loadDirectory(currentPath);
    };

    const navigateTo = (folderName: string) => {
        const sep = shellType === "powershell" && !listedPath.includes("/") ? "\\" : "/";
        const next = listedPath.endsWith(sep) ? listedPath + folderName : listedPath + sep + folderName;
        loadDirectory(next);
    };

    const goUp = () => {
        const up = parentPath(listedPath);
        if (up) loadDirectory(up);
    };

    const goHome = () => {
        loadDirectory(shellType === "powershell" ? "C:\\" : "~/");
    };

    const refresh = useCallback(() => loadDirectory(listedPath), [loadDirectory, listedPath]);

    return {
        state: {
            connected,
            connecting,
            link,
            currentPath, setCurrentPath,
            listedPath,
            items,
            reading,
            shellType,
            error,
            setError,
        },
        actions: {
            loadDirectory,
            refresh,
            handlePathSubmit,
            navigateTo,
            goUp,
            goHome,
        },
        /** 使用者關掉連線：不再重連，直到按「重新連線」。/ The person closes the connection: nothing reconnects until they ask. */
        disconnect: () => {
            socketRef.current?.close();
            setConnected(false);
            setConnecting(false);
            setReading(null);
            setError(null);
            setLink("closed");
        },
        reconnect: () => {
            setError(null);
            setConnecting(true);
            setLink("connecting");
            socketRef.current?.reconnect();
        }
    };
}
