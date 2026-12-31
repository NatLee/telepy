"use client";

/**
 * 檔案管理的 REST 操作（/api/sftp/*）：建資料夾 / 新檔案、改名、搬移、複製、權限、刪除（先數再刪）、stat、文字檔讀寫、
 * 下載（一次性連結，瀏覽器自己下載：直接寫到磁碟、有自己的進度；資料夾 / 多選是邊打包邊送的 zip），以及上傳佇列
 * （同時 3 個、每個分段送、斷了重送那段、可以取消；資料夾整個傳）。全部走後端連線池共用的那條 SFTP channel。
 * 「現在在做什麼」（busy）給 info 視覺說明用；做得久的（數、刪、複製、搬、改權限）伺服器會說做到哪（`working`，`components/flow/ServerWait.tsx`
 * 顯示），請求被前面的代理切斷了也等得到結果。錯誤碼 → `files.err.*`。
 * File-manager REST operations: downloads go through one-time links the browser opens itself (straight to disk, its
 * own progress; folders / several items stream as one zip), and the upload queue sends files in parts (three at a
 * time, failed parts resent, cancellable, folders included). `busy` feeds the FileFlow diagram. What takes long (counting,
 * deleting, copying, moving, permissions) is told by the server as it goes (`working`, shown by `components/flow/ServerWait.tsx`),
 * and its result arrives though a proxy in front cuts the request.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useWaits } from "@/hooks/useWaits";
import { useI18n } from "@/lib/i18n";
import { baseName, failuresText, fileErrorKey, isActiveUpload, joinPath, nextUploads, type Busy, type BusyKind, type Failure, type UploadJob } from "@/lib/fileManager";
import { longFetch, LongRequestLost } from "@/lib/longFetch";
import { foldersToCreate, newUploadId, safeRel, type LocalItem, type UnfinishedUpload } from "@/lib/uploadParts";
import { cancelUpload, uploadInParts } from "@/lib/uploadXhr";
import type { FileJob, FileWork } from "@/lib/waits";

export interface OpResult<T = Record<string, unknown>> {
    ok: boolean;
    status: number;
    data: T | null;
    code: string | null;
    /** 已翻譯的錯誤訊息。/ The translated error message. */
    message: string;
}

export interface Tally {
    files: number;
    dirs: number;
    links: number;
    bytes: number;
    entries: number;
    truncated: boolean;
}

export interface FileStat {
    path: string;
    name: string;
    type: "file" | "directory" | "symlink";
    size: number;
    mode: string;
    permissions: string;
    uid: number | null;
    gid: number | null;
    mtime: string | null;
    mtime_epoch: number | null;
    link_target: string | null;
    target_type: string | null;
}

export interface TextFile {
    path: string;
    name: string;
    size: number;
    mtime_epoch: number | null;
    mode: string;
    content?: string;
}

/** 讓瀏覽器自己打開下載連結（Content-Disposition: attachment，頁面不會離開）。/ Let the browser download a link. */
function startBrowserDownload(url: string) {
    const a = document.createElement("a");
    a.href = `${process.env.NEXT_PUBLIC_API_BASE || ""}${url}`;
    a.rel = "noopener";
    a.download = "";
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
}

const BUSY: Record<FileWork, BusyKind> = { fileCount: "counting", fileDelete: "deleting", fileCopy: "copying", fileMove: "moving", fileChmod: "chmod" };

let nextJobId = 1;
/** 有「正在上傳」的未完成上傳時多久再看一次。/ How soon an "uploading now" entry is looked at again. */
const UNFINISHED_RECHECK = 15_000;

/** `live` = 檔案連線沒有被關掉：關掉之後不再自己去問裝置。/ `live` = the person has not closed the file connection: once closed, nothing asks the device by itself. */
export function useFileOps(serverId: string, username: string, currentPath: string, reload: () => void, live = true) {
    const { t } = useI18n();
    const { showError, showSuccess, showToast } = useToast();
    const [busy, setBusy] = useState<Busy | null>(null);
    /** 還在做的，每一件各自說做到哪。/ What is still being done, each telling how far it is. */
    const { waits: working, start } = useWaits<FileJob>();
    const [uploads, setUploads] = useState<UploadJob[]>([]);
    const started = useRef(new Set<number>());
    /** 排隊中的 File 物件（state 裡只放可序列化的欄位）。/ The queued File objects. */
    const filesRef = useRef(new Map<number, File>());
    /** 傳到一半的可以停。/ Running uploads can be stopped. */
    const abortsRef = useRef(new Map<number, AbortController>());
    /** 全部取消過幾次：還沒排進佇列的那批看到變了就不排。/ Bumped by "cancel all": a batch not queued yet then never is. */
    const cancelledAll = useRef(0);
    /** 還沒排進佇列的有幾批（在讀拖進來的資料夾、在建資料夾）。/ Batches not queued yet: a drop being read, folders being created. */
    const [preparing, setPreparing] = useState(0);
    const prepare = useCallback(async (work: (cancelled: () => boolean) => Promise<void>) => {
        const round = cancelledAll.current;
        setPreparing((n) => n + 1);
        try {
            await work(() => round !== cancelledAll.current);
        } finally {
            setPreparing((n) => n - 1);
        }
    }, []);
    const reloadRef = useRef(reload);
    useEffect(() => {
        reloadRef.current = reload;
    }, [reload]);

    const base = useCallback((op: string) => `/api/sftp/${op}/${serverId}/${encodeURIComponent(username)}`, [serverId, username]);
    const pathOf = useCallback((name: string) => joinPath(currentPath, name), [currentPath]);

    const errorText = useCallback(
        (res: Pick<Response, "status">, data: { code?: string; error?: string; path?: string } | null) => {
            const key = fileErrorKey(data?.code);
            return key ? t(key, { path: data?.path ?? "" }) : responseError(res, data, t("files.genericError"));
        },
        [t],
    );

    /** 打一個操作；不吐 toast（呼叫端決定）。/ One call; the caller decides what to show. */
    const request = useCallback(
        async <T,>(op: string, init: { method?: string; body?: unknown; query?: string } = {}, kind?: BusyKind, count?: number): Promise<OpResult<T>> => {
            if (kind) setBusy({ kind, count });
            try {
                const res = await apiFetch(`${base(op)}${init.query ?? ""}`, {
                    method: init.method ?? "POST",
                    body: init.body === undefined ? undefined : JSON.stringify(init.body),
                });
                const data = await readJson<T & { code?: string; error?: string }>(res);
                return { ok: res.ok, status: res.status, data, code: data?.code ?? null, message: res.ok ? "" : errorText(res, data) };
            } catch (e) {
                return { ok: false, status: 0, data: null, code: null, message: t("files.err.network", { error: e instanceof Error ? e.message : String(e) }) };
            } finally {
                if (kind) setBusy(null);
            }
        },
        [base, errorText, t],
    );

    /**
     * [`request`]，給做得久的：邊做邊聽得到做到哪，請求被切斷也等得到結果；結果沒有來就重讀這個資料夾，看得出做到哪裡。`of` = 已經知道一共有幾個。
     * `request` for what takes long: how far it is comes in while it runs, and the result though the request is cut. When none came,
     * the folder is read again, which shows how far it got. `of`: how many there are, when that is known already.
     */
    const work = useCallback(
        async <T,>(what: FileWork, op: string, body: { paths: string[] } & Record<string, unknown>, { query = "", of }: { query?: string; of?: number } = {}): Promise<OpResult<T>> => {
            const { told, end } = start({ what, count: body.paths.length });
            try {
                const res = await longFetch<T & { code?: string; error?: string }>(`${base(op)}${query}`, { method: "POST", body: JSON.stringify(body) }, { ...told, onStep: (step) => told.onStep(of ? { ...step, of } : step) });
                return { ok: res.ok, status: res.status, data: res.body, code: res.body?.code ?? null, message: res.ok ? "" : errorText(res, res.body) };
            } catch (e) {
                const lost = e instanceof LongRequestLost;
                if (lost) reloadRef.current();
                return { ok: false, status: 0, data: null, code: null, message: lost ? t("api.cutNoResult") : t("files.err.network", { error: e instanceof Error ? e.message : String(e) }) };
            } finally {
                end();
            }
        },
        [base, start, errorText, t],
    );

    /** 批次結果：有失敗就說第一個為什麼。/ Batch results: explain the first failure. */
    const reportFailures = useCallback(
        (failed: Failure[] | undefined) => {
            if (!failed?.length) return false;
            showError(failuresText(t, failed));
            return true;
        },
        [showError, t],
    );

    /** 說結果，有動到的就重讀。/ Tell how it went, and read again what it changed. */
    const tell = useCallback(
        (r: OpResult<{ failed?: Failure[] }>, success: string) => {
            if (!r.ok) {
                showError(r.message);
                return false;
            }
            const failed = reportFailures(r.data?.failed);
            if (!failed) showSuccess(success);
            reloadRef.current();
            return !failed;
        },
        [reportFailures, showError, showSuccess],
    );
    const simple = useCallback(async (op: string, body: unknown, kind: BusyKind, success: string) => tell(await request(op, { body }, kind), success), [request, tell]);

    const mkdir = useCallback((name: string) => simple("mkdir", { path: pathOf(name) }, "creating", t("files.done.mkdir", { name })), [simple, pathOf, t]);
    const touch = useCallback((name: string) => simple("touch", { path: pathOf(name) }, "creating", t("files.done.touch", { name })), [simple, pathOf, t]);
    const rename = useCallback(
        (from: string, to: string) => simple("rename", { from: pathOf(from), to: pathOf(to) }, "renaming", t("files.done.rename", { name: to })),
        [simple, pathOf, t],
    );
    const move = useCallback(
        async (names: string[], destination: string) => tell(await work("fileMove", "rename", { paths: names.map(pathOf), destination }), t("files.done.move", { count: names.length, dest: baseName(destination) })),
        [work, tell, pathOf, t],
    );
    const copy = useCallback(
        async (names: string[], destination: string) => tell(await work("fileCopy", "copy", { paths: names.map(pathOf), destination }), t("files.done.copy", { count: names.length, dest: baseName(destination) })),
        [work, tell, pathOf, t],
    );
    const chmod = useCallback(
        async (names: string[], mode: string, recursive: boolean) => tell(await work("fileChmod", "chmod", { paths: names.map(pathOf), mode, recursive }), t("files.done.chmod", { mode })),
        [work, tell, pathOf, t],
    );
    const countDelete = useCallback((names: string[]) => work<Tally>("fileCount", "delete", { paths: names.map(pathOf) }, { query: "?count=1" }), [work, pathOf]);
    const remove = useCallback(
        async (names: string[], counted: Tally) => {
            const r = await work<{ removed: number; failed?: Failure[] }>("fileDelete", "delete", { paths: names.map(pathOf) }, { of: counted.truncated ? undefined : counted.entries });
            if (!r.ok) {
                showError(r.message);
                return false;
            }
            if (!reportFailures(r.data?.failed)) showSuccess(t("files.done.delete", { count: r.data?.removed ?? 0 }));
            reloadRef.current();
            return true;
        },
        [work, pathOf, reportFailures, showError, showSuccess, t],
    );
    const stat = useCallback((name: string) => request<FileStat>("stat", { method: "GET", query: `?path=${encodeURIComponent(pathOf(name))}` }, "reading"), [request, pathOf]);
    const readText = useCallback((path: string) => request<TextFile>("text", { method: "GET", query: `?path=${encodeURIComponent(path)}` }, "reading"), [request]);
    const saveText = useCallback(
        (path: string, content: string, opened: { mtime: number | null; size: number }, force = false) =>
            request<TextFile>("text", { method: "PUT", body: { path, content, mtime: opened.mtime ?? undefined, size: opened.size, force } }, "saving"),
        [request],
    );

    /** 原始檔案內容（圖片預覽）。/ Raw bytes (image preview). */
    const fetchBlob = useCallback(
        async (path: string): Promise<Blob | null> => {
            setBusy({ kind: "reading" });
            try {
                const res = await apiFetch(`${base("download")}?path=${encodeURIComponent(path)}`);
                return res.ok ? await res.blob() : null;
            } catch {
                return null;
            } finally {
                setBusy(null);
            }
        },
        [base],
    );

    /**
     * 下載（完整路徑）：一個檔案 = 檔案本身，資料夾 / 多個 = 一個邊打包邊送的 zip。先拿一次性連結，再讓瀏覽器自己下載。
     * Download: one file = the file, a folder or several = one streamed zip. A one-time link, opened by the browser.
     */
    const download = useCallback(
        async (paths: string[]) => {
            if (!paths.length) return;
            const r = await request<{ url: string; name: string; zip: boolean }>("download-link", { body: { paths } }, "downloading", paths.length);
            if (!r.ok || !r.data?.url) {
                showError(t("files.downloadFailed", { error: r.message || t("files.genericError") }));
                return;
            }
            startBrowserDownload(r.data.url);
            showSuccess(t(r.data.zip ? "files.downloadStartedZip" : "files.downloadStarted", { name: r.data.name }));
        },
        [request, showError, showSuccess, t],
    );

    // ------------------------------------------------------------ uploads

    // ------------------------------------------------------------ unfinished uploads (the ledger)

    /** 這個資料夾裡沒傳完的上傳（Telepy 記下的暫存檔）。/ Unfinished uploads into this folder (Telepy's own part files). */
    const [unfinished, setUnfinished] = useState<UnfinishedUpload[]>([]);
    /** 等別的請求回來才看清單的（捨棄之後）要看現在關了沒。/ A look that waited for another request (after a discard) asks whether it is closed by now. */
    const liveRef = useRef(live);
    useEffect(() => { liveRef.current = live; }, [live]);
    /** 現在在哪個資料夾：回答晚到了，也不能把別的資料夾的放進來（「繼續」會照這裡的清單去取代檔案）。/ The folder shown now: an answer that comes late must
     * not bring another folder's entries in here ("Continue" replaces files by this list). */
    const here = useRef(currentPath);
    useEffect(() => { here.current = currentPath; }, [currentPath]);
    const loadUnfinished = useCallback(async () => {
        const shown = () => here.current === currentPath;
        if (!currentPath || !live || !liveRef.current || !shown()) return;
        const r = await request<{ uploads: UnfinishedUpload[] }>("uploads", { method: "GET", query: `?dir=${encodeURIComponent(currentPath)}` });
        if (shown()) setUnfinished(r.ok && Array.isArray(r.data?.uploads) ? r.data.uploads : []);
    }, [currentPath, request, live]);
    useEffect(() => {
        setUnfinished([]);
        void loadUnfinished();
    }, [loadUnfinished]);
    // 「正在上傳」的那一筆可能是剛關掉的分頁：過一下再看一次，才會變成可以繼續 / 捨棄。
    // An "uploading now" entry may be a tab that just closed: look again shortly so it becomes continuable.
    useEffect(() => {
        if (!unfinished.some((u) => u.active)) return;
        const timer = setTimeout(() => void loadUnfinished(), UNFINISHED_RECHECK);
        return () => clearTimeout(timer);
    }, [unfinished, loadUnfinished]);

    /** 捨棄一個沒傳完的上傳（自己的；擁有者 / Admin 可以捨棄別人的）。/ Discard an unfinished upload. */
    const discardUnfinished = useCallback(
        async (u: UnfinishedUpload) => {
            const r = await request("upload-part", { method: "DELETE", query: `?${new URLSearchParams({ path: u.target, upload: u.upload }).toString()}` }, "deleting");
            if (!r.ok) showError(r.message);
            await loadUnfinished();
            reloadRef.current();
        },
        [request, showError, loadUnfinished],
    );

    /**
     * 排進佇列。`items` 的 `rel` 是相對路徑（資料夾上傳時含資料夾，`parents` 會把它們建起來）；`emptyDirs` 先建。`mayReplace` 說哪些
     * 可以取代同名的檔案（沒給 = 都不行）；`target` 是「繼續」用的：那個上傳本來要去的地方，不管現在看著哪個資料夾。
     * Queue files; `rel` may hold folders (created on the way); `emptyDirs` are created first. `mayReplace` says which may
     * replace a file of the same name (none without it); `target` is for "Continue": where that upload was going, whatever folder is shown now.
     */
    const enqueue = useCallback(
        (items: LocalItem[], opts: { mayReplace?: (rel: string) => boolean; emptyDirs?: string[]; target?: string } = {}) => prepare(async (cancelled) => {
            const dir = currentPath;
            for (const d of foldersToCreate(opts.emptyDirs ?? [])) {
                if (cancelled()) return;
                // 已經有了沒關係。/ "exists" is fine.
                await request("mkdir", { body: { path: joinPath(dir, d) } });
            }
            if (cancelled()) return;
            if (!items.length) {
                if (opts.emptyDirs?.length) reloadRef.current();
                return;
            }
            const jobs: UploadJob[] = items.map(({ file, rel }) => {
                const clean = safeRel(rel) || file.name;
                return {
                    id: nextJobId++,
                    name: clean,
                    size: file.size,
                    loaded: 0,
                    state: "queued",
                    dir,
                    target: opts.target ?? joinPath(dir, clean),
                    overwrite: opts.mayReplace?.(clean) ?? false,
                    parents: clean.includes("/"),
                    upload: newUploadId(),
                    retry: 0,
                };
            });
            filesRef.current = new Map([...filesRef.current, ...jobs.map((j, i) => [j.id, items[i].file] as const)]);
            setUploads((prev) => [...prev.filter(isActiveUpload), ...jobs]);
        }),
        [currentPath, request, prepare],
    );
    const patchJob = useCallback((id: number, patch: Partial<UploadJob>) => setUploads((prev) => prev.map((j) => (j.id === id ? { ...j, ...patch } : j))), []);

    useEffect(() => {
        const ids = nextUploads(uploads).filter((id) => !started.current.has(id));
        if (!ids.length) {
            const finished = uploads.length > 0 && !uploads.some(isActiveUpload);
            if (finished && started.current.size > 0) {
                started.current.clear();
                const failed = uploads.filter((j) => j.state === "failed" && !j.kept);
                const kept = uploads.filter((j) => j.kept);
                const done = uploads.filter((j) => j.state === "done").length;
                if (failed.length) showError(t("files.uploadSomeFailed", { count: failed.length, name: failed[0].name, reason: failed[0].error ?? "" }));
                else if (kept.length) showToast(t("files.upload.keptToast", { name: kept[0].name, count: kept.length }), "warning");
                else if (done) showSuccess(t("files.uploadedCount", { count: done }));
                reloadRef.current();
                void loadUnfinished();
            }
            return;
        }
        for (const id of ids) {
            started.current.add(id);
            const job = uploads.find((j) => j.id === id)!;
            const file = filesRef.current.get(id);
            patchJob(id, { state: "uploading" });
            if (!file) {
                patchJob(id, { state: "failed", error: t("files.genericError") });
                continue;
            }
            const abort = new AbortController();
            abortsRef.current.set(id, abort);
            let keepFile = false;
            uploadInParts({ start: base("upload-start"), part: base("upload-part") }, file, {
                upload: job.upload,
                lease: job.lease,
                target: job.target,
                overwrite: job.overwrite,
                parents: job.parents,
                onProgress: (loaded) => patchJob(id, { loaded }),
                onRetry: (retry) => patchJob(id, { retry }),
                onWaitingOther: (waitingOther) => patchJob(id, { waitingOther }),
                onStarted: ({ upload, lease, resumedFrom }) => patchJob(id, { upload, lease, resumedFrom }),
                signal: abort.signal,
            })
                .then((r) => {
                    if (r.ok) patchJob(id, { state: "done", loaded: job.size, retry: 0, kept: false });
                    else {
                        const key = fileErrorKey(r.code);
                        // 同名衝突時傳好的部分還在裝置上：留著本機檔案，「取代」就不必重傳。
                        // On a name clash the upload waits on the device: keep the local file so replacing needs no re-upload.
                        keepFile = !!r.kept;
                        patchJob(id, {
                            state: "failed",
                            retry: 0,
                            kept: !!r.kept,
                            upload: r.upload,
                            lease: r.lease,
                            error: r.kept ? t("files.upload.keptNote") : key ? t(key, { path: r.path ?? "" }) : r.error || (r.status ? `HTTP ${r.status}` : t("files.err.network", { error: "" })),
                        });
                    }
                })
                .catch((e) => {
                    if (e instanceof DOMException && e.name === "AbortError") patchJob(id, { state: "cancelled", retry: 0 });
                    else patchJob(id, { state: "failed", retry: 0, error: e instanceof Error ? e.message : String(e) });
                })
                .finally(() => {
                    if (!keepFile) filesRef.current.delete(id);
                    abortsRef.current.delete(id);
                });
        }
    }, [uploads, base, patchJob, showError, showSuccess, showToast, t, loadUnfinished]);

    /** 取消一個（排隊中的直接拿掉；傳到一半的停下來並刪裝置上的暫存檔）。/ Cancel one upload. */
    const cancelUploads = useCallback(
        (ids?: number[]) => {
            if (!ids) cancelledAll.current += 1;
            const which = (j: UploadJob) => isActiveUpload(j) && (!ids || ids.includes(j.id));
            for (const j of uploads.filter(which)) {
                const abort = abortsRef.current.get(j.id);
                if (abort) {
                    abort.abort();
                    void cancelUpload(base("upload-part"), j.target, j.upload);
                }
                filesRef.current.delete(j.id);
            }
            setUploads((prev) => prev.map((j) => (which(j) ? { ...j, state: "cancelled", retry: 0 } : j)));
        },
        [uploads, base],
    );

    /** 同名衝突後選「取代」：同一個上傳接著用（裝置上已經傳完，只差改名）。/ Replace after a name clash: no re-upload. */
    const replaceKept = useCallback(
        (id: number) => {
            if (!filesRef.current.has(id)) return;
            started.current.delete(id);
            setUploads((prev) => prev.map((j) => (j.id === id && j.kept ? { ...j, state: "queued", overwrite: true, kept: false, error: undefined, retry: 0 } : j)));
        },
        [],
    );

    /** 同名衝突後選「捨棄」：刪掉裝置上傳好的部分。/ Discard after a name clash: remove what was uploaded. */
    const discardKept = useCallback(
        (id: number) => {
            const job = uploads.find((j) => j.id === id && j.kept);
            if (!job) return;
            void cancelUpload(base("upload-part"), job.target, job.upload).then(() => void loadUnfinished());
            filesRef.current.delete(id);
            patchJob(id, { state: "cancelled", kept: false });
        },
        [uploads, base, patchJob, loadUnfinished],
    );

    // 面板收起來（終端機頁切到工具箱）時，傳到一半的照樣在背景傳完，跟以前一樣；排隊中的等面板回來。
    // A hidden panel (terminal page → Toolbox) lets running uploads finish in the background, as before.

    const clearUploads = useCallback(() => setUploads((prev) => prev.filter(isActiveUpload)), []);

    const uploading = uploads.filter(isActiveUpload).length;
    const newest = [...working.keys()].at(-1);
    const effectiveBusy: Busy | null = busy ?? (newest ? { kind: BUSY[newest.what], count: newest.count } : uploading ? { kind: "uploading", count: uploading } : null);

    return {
        busy: effectiveBusy,
        working,
        uploads,
        preparing: preparing > 0,
        prepare,
        enqueue,
        cancelUploads,
        clearUploads,
        replaceKept,
        discardKept,
        unfinished,
        loadUnfinished,
        discardUnfinished,
        pathOf,
        mkdir,
        touch,
        rename,
        move,
        copy,
        chmod,
        countDelete,
        remove,
        stat,
        readText,
        saveText,
        fetchBlob,
        download,
    };
}

export type FileOps = ReturnType<typeof useFileOps>;
