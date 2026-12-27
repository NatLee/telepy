/**
 * 建立通道精靈邏輯：裝置 → 登入帳號 → 授權 Telepy → 連線 → 驗證。
 * Create-tunnel wizard logic: device → login accounts → authorize Telepy → connect → verify.
 * - Step 1 送出才建立通道（取得 id / reverse_port）；建立後 Step 1 鎖定，返回不會再建一條。
 *   The tunnel is created when step 1 is submitted; afterwards step 1 is read-only so Back never creates a second one.
 * - Step 4 的一次性網址用 /tunnels/server/script/one-time/token（單次、10 分鐘）。
 *   Step 4 one-liners use single-use, 10-minute script URLs.
 * - Step 5 以 /api/sftp/shell/{id}/{username} 實際透過隧道登入每個帳號（與網頁終端機同一條路）。
 *   Step 5 really logs in as each account through the tunnel via /api/sftp/shell (the web terminal's path).
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useTunnelConnectionWebSocket } from "@/lib/websocket";
import { useI18n } from "@/lib/i18n";
import { serverNameErrorKey, tunnelNameProblem } from "@/lib/tunnelName";
import { accountNameProblem } from "@/lib/accountName";
import { useTunnelNameError } from "@/components/tunnels/TunnelNameHelp";
import { summonTapi } from "@/lib/tapiCameos";
import { configPath } from "@/lib/configPath";
import { reportPrefix, saveAliasPrefix } from "@/lib/aliasPrefix";
import { useAliasPrefixHistory } from "@/hooks/useAliasPrefixHistory";
import type { TunnelConfigData } from "@/lib/connectData";
import {
    bareKey,
    checkPublicKey,
    classifyLoginError,
    oneTimeCommand,
    type ConnectMethod,
    type DeviceOs,
    type LoginFailure,
} from "@/lib/tunnelSetup";

export type WizardStep = 1 | 2 | 3 | 4 | 5;

export interface CreatedTunnel {
    id: number;
    reversePort: number;
    name: string;
    /** 這條通道自己的服務公鑰（裝置要授權的那把）。/ The tunnel's own service key, the one the device authorizes. */
    serviceKey: string | null;
}

export interface Account {
    id: number;
    username: string;
}

export interface PublicKeyItem {
    id: number;
    name: string;
    key: string;
}

export interface LoginCheck {
    state: "idle" | "checking" | "ok" | "fail";
    failure?: LoginFailure;
    message?: string;
    shell?: string;
}

export interface DeviceErrors {
    key?: string;
    name?: string;
    port?: string;
}

/** 之前做過的步驟因為後來的修改需要重新確認的原因。/ Why an earlier-finished step needs another look after a later change. */
export type ReviewReason =
    | { kind: "accountsAdded"; names: string[] }
    | { kind: "keysChanged" }
    | { kind: "offline" }
    | { kind: "unverified"; names: string[] };

interface OneTime {
    command: string;
    loading: boolean;
    error?: string;
}

const isPort = (v: string) => /^\d+$/.test(v) && Number(v) >= 1 && Number(v) <= 65535;

export function useCreateTunnelWizard() {
    const { showSuccess, showError } = useToast();
    const { t } = useI18n();
    const nameError = useTunnelNameError();

    const [step, setStepState] = useState<WizardStep>(1);
    const [maxStep, setMaxStep] = useState<WizardStep>(1);

    // ── Step 1：裝置 / Device ──
    const [sshKey, setSshKey] = useState("");
    const [hostName, setHostName] = useState("");
    const [nameTouched, setNameTouched] = useState(false);
    const [sshPort, setSshPort] = useState("22");
    const [errors, setErrors] = useState<DeviceErrors>({});
    // 伺服器說的名稱錯誤是在說哪個名稱：欄位裡不是那個名稱了就不顯示（回應在改了名稱之後才到）。null = 這裡自己算的。
    // Which name the server's name error is about: not shown once the field holds another (the answer arrived after
    // the name was edited). null = worked out here.
    const [nameErrorAbout, setNameErrorAbout] = useState<string | null>(null);
    const [creating, setCreating] = useState(false);
    const [created, setCreated] = useState<CreatedTunnel | null>(null);
    const keyCheck = useMemo(() => checkPublicKey(sshKey), [sshKey]);

    // ── Step 2：登入帳號 / Login accounts ──
    const [accounts, setAccounts] = useState<Account[]>([]);
    const [newAccount, setNewAccount] = useState("");
    const [addingAccount, setAddingAccount] = useState(false);

    // ── Step 3：授權金鑰 / Authorize keys ──
    // 舊後端沒有每條通道的金鑰時才用全站的服務金鑰清單。/ The site-wide list is only a fallback for a backend without per-tunnel keys.
    const [fetchedServiceKeys, setServiceKeys] = useState<PublicKeyItem[]>([]);
    const [userKeys, setUserKeys] = useState<PublicKeyItem[]>([]);
    const [keysLoading, setKeysLoading] = useState(false);
    const [excludedUserKeys, setExcludedUserKeys] = useState<Set<number>>(new Set());
    // 裝置的金鑰清單從哪裡開始："mine" = 我所有的金鑰（Telepy 連上後自己裝），"empty" = 空的。
    // Where the device key list starts: "mine" = all my keys (Telepy installs them itself), "empty" = nothing.
    const [keyList, setKeyList] = useState<"mine" | "empty">("mine");
    // 我的個人金鑰（名稱 + 去掉註解的公鑰）：數量決定「放入我的金鑰」能不能選，公鑰用來認出「貼的就是我的個人金鑰」。
    // My personal keys (name + comment-free key): the count gates "install my keys", the keys spot a pasted personal key.
    const [myKeys, setMyKeys] = useState<{ name: string; bare: string }[] | null>(null);
    const myKeyCount = myKeys?.length ?? null;
    const [deviceOs, setDeviceOs] = useState<DeviceOs>("unix");
    // 按「我已經執行了」那一刻的帳號與金鑰；之後再新增帳號或改金鑰，Step 3 就要重做。
    // Accounts and keys at the moment "I've run it" was pressed; adding an account or changing keys later means redo.
    const [authorizedFor, setAuthorizedFor] = useState<{ accounts: string[]; keys: string } | null>(null);

    // ── Step 4：連線 / Connect ──
    const [method, setMethod] = useState<ConnectMethod>("autossh-service");
    // 一律自動：先 SSH 的 port，不通才走網頁的 port（沒有東西可選，每個入口都一樣）。只有 ssh / autossh / systemd 三種
    // 腳本帶得了載體；PowerShell 與 Docker 只走 SSH 的 port。
    // Always automatic: the SSH port first, the web port when blocked (nothing to choose, the same everywhere). Only the
    // ssh / autossh / systemd scripts carry a carrier; PowerShell and Docker use the SSH port only.
    const transportSupported = method === "ssh" || method === "autossh" || method === "autossh-service";
    const effectiveTransport: "auto" | "ssh" = transportSupported ? "auto" : "ssh";
    const [serviceAccountId, setServiceAccountId] = useState<number | null>(null);
    const [oneTime, setOneTime] = useState<Record<string, OneTime>>({});
    const [scripts, setScripts] = useState<Record<string, string>>({});
    const { status } = useTunnelConnectionWebSocket(created ? String(created.id) : null);
    const connected = status?.is_connected === true;
    const rttMs: number | null = typeof status?.rtt_ms === "number" ? status.rtt_ms : null;
    // 「上次渲染以來的資訊」模式：連上過一次就記住，之後離線要提醒。/ Remember a past connection so going offline can be flagged.
    const [everConnected, setEverConnected] = useState(false);
    if (connected && !everConnected) setEverConnected(true);

    // ── Step 5：驗證 / Verify ──
    const [checks, setChecks] = useState<Record<string, LoginCheck>>({});
    // 筆電的 ssh 設定：整個回應（共用的安裝元件要用），讀不到時說是哪一種。/ The laptop's ssh config: the whole response
    // (the shared installer needs it), and which way it failed when it did.
    const [configData, setConfigData] = useState<TunnelConfigData | null>(null);
    const [configProblem, setConfigProblem] = useState<"none" | "error" | null>(null);
    const { version: configRound } = useAliasPrefixHistory();
    const [configLoading, setConfigLoading] = useState(false);

    const setStep = useCallback((next: WizardStep) => {
        setStepState(next);
        setMaxStep((m) => (next > m ? next : m));
    }, []);

    /** 已到過的步驟才能點；建立通道前只能停在 Step 1。/ Only visited steps are reachable; nothing past step 1 before creation. */
    const goTo = useCallback((next: WizardStep) => {
        if (next <= maxStep && (next === 1 || created)) setStepState(next);
    }, [maxStep, created]);

    // ── Step 1 ──
    const onKeyChange = (value: string) => {
        setSshKey(value);
        setErrors((e) => ({ ...e, key: undefined }));
        const parsed = checkPublicKey(value);
        // 名稱沒被手動改過時，跟著公鑰註解走。/ Follow the key comment until the user edits the name.
        if (!nameTouched && parsed.kind === "valid" && parsed.comment) setHostName(parsed.comment);
    };
    const onNameChange = (value: string) => {
        setHostName(value);
        setNameTouched(true);
        setErrors((e) => ({ ...e, name: undefined }));
    };
    const onPortChange = (value: string) => {
        setSshPort(value.replace(/\D/g, "").slice(0, 5));
        setErrors((e) => ({ ...e, port: undefined }));
    };

    /** 伺服器因為管理員的名單拒絕名稱時的那句（其他的回 null）。/ The text when the server refuses a name for the administrators' list (null otherwise). */
    const serverNameText = (codeOrMessage: string | null | undefined) => {
        const key = serverNameErrorKey(codeOrMessage);
        return key ? t(key) : null;
    };

    const submitDevice = async (e: React.FormEvent) => {
        e.preventDefault();
        if (created) {
            setStep(2);
            return;
        }
        const next: DeviceErrors = {};
        if (keyCheck.kind === "empty") next.key = t("wizard.device.keyRequired");
        else if (keyCheck.kind === "private") next.key = t("wizard.device.keyPrivate");
        else if (keyCheck.kind === "invalid") next.key = t("wizard.device.keyInvalid");
        const name = hostName.trim();
        // 規則同後端（`lib/tunnelName.ts`）：名稱會變成 ssh 的主機名稱。/ The backend's rule: the name becomes the ssh host name.
        const nameProblem = tunnelNameProblem(name);
        if (nameProblem === "name_empty") next.name = t("wizard.device.nameRequired");
        else if (nameProblem) next.name = nameError(name) ?? undefined;
        if (!isPort(sshPort)) next.port = t("wizard.device.portInvalid");
        setErrors(next);
        setNameErrorAbout(null);
        if (Object.keys(next).length > 0 || keyCheck.kind !== "valid") return;

        setCreating(true);
        try {
            const tokenRes = await apiFetch("/api/reverse/issue/token");
            const tokenData = await readJson<{ token?: string }>(tokenRes);
            if (!tokenRes.ok || !tokenData?.token) throw new Error(t("wizard.issueTokenFailed"));
            const payload = {
                key: keyCheck.normalized,
                host_friendly_name: name,
                ssh_port: Number(sshPort),
                key_list: keyList === "mine" && (myKeyCount ?? 0) > 0 ? "mine" : "empty",
            };

            // 先查重複，給欄位上的友善訊息（建立時的 UNIQUE 錯誤很難讀）。
            // Check duplicates first for friendly field errors (the create call's UNIQUE error is cryptic).
            const dupRes = await apiFetch(`/api/reverse/create/key/duplicate/${tokenData.token}`, {
                method: "POST",
                body: JSON.stringify(payload),
            });
            if (!dupRes.ok) {
                const dup = await readJson<{ host_friendly_name_exists?: boolean; host_friendly_name_problem?: string | null; key_exists?: boolean; key_reason?: string | null }>(dupRes);
                if (dup?.host_friendly_name_exists || dup?.host_friendly_name_problem || dup?.key_exists) {
                    // 金鑰不能用的原因：別人的裝置金鑰、個人金鑰、服務金鑰、太弱。/ Why the key cannot be used.
                    const keyError = !dup.key_exists ? undefined
                        : dup.key_reason === "personal" ? t("wizard.device.keyPersonal")
                        : dup.key_reason === "service" ? t("wizard.device.keyService")
                        : dup.key_reason === "invalid" ? t("wizard.device.keyWeak")
                        : t("wizard.device.keyTaken");
                    setNameErrorAbout(name);
                    setErrors({
                        // 規則的原因這裡自己算得出來；管理員的名單只有伺服器知道（`name_refused`）。/ A rule's reason can be worked
                        // out here; the administrators' list is known to the server only (`name_refused`).
                        name: dup.host_friendly_name_problem ? (nameError(name) ?? serverNameText(dup.host_friendly_name_problem) ?? t("wizard.device.nameRequired")) : dup.host_friendly_name_exists ? t("tunnelName.taken") : undefined,
                        key: keyError,
                    });
                    return;
                }
            }

            const res = await apiFetch(`/api/reverse/create/key/${tokenData.token}`, {
                method: "POST",
                body: JSON.stringify(payload),
            });
            const data = await readJson<{ id?: number; reverse_port?: number; host_friendly_name?: string; service_key?: string; error?: string }>(res);
            if (!res.ok || !data?.id || !data.reverse_port) {
                // 檢查之後名單才改的話，建立這一步才被擋：一樣寫在名稱欄位上。/ When the list changed after the check,
                // it is this step that refuses: said at the name field all the same.
                const refused = serverNameText(data?.error);
                if (refused) {
                    setNameErrorAbout(name);
                    setErrors({ name: refused });
                }
                else showError(responseError(res, data, t("wizard.createFailed")));
                return;
            }
            setCreated({ id: data.id, reversePort: data.reverse_port, name: data.host_friendly_name ?? name, serviceKey: typeof data.service_key === "string" ? data.service_key : null });
            showSuccess(t("wizard.tunnelCreated", { name, port: data.reverse_port }));
            setStep(2);
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (err: any) {
            showError(err?.message || t("wizard.createFailed"));
        } finally {
            setCreating(false);
        }
    };

    /** 放棄這條還沒有裝置連過的通道（路由器改用一行指令，第 4 步）：刪掉它，成功（或早就不在）才回 true。呼叫的人接著讓整頁重來，
     * 所以這裡不清狀態。刪之前問一次伺服器：即時狀態斷線時這頁不知道裝置已經連上，連著的不刪。
     * Give up this tunnel no device has used (a router moving to the one command, step 4): deletes it, true only once it is
     * gone (or already was). The caller then starts the page over, so no state is cleared here. The server is asked first:
     * with the live status cut off this page can't know a device came in, and a connected tunnel is not deleted. */
    const discard = async (): Promise<boolean> => {
        if (!created) return false;
        try {
            const check = await apiFetch(`/api/reverse/server/${created.id}/delete-check`);
            if (check.status === 404) return true;
            const now = await readJson<{ online?: boolean }>(check);
            if (!check.ok || typeof now?.online !== "boolean") {
                showError(responseError(check, now, t("tunnels.deleteFailed")));
                return false;
            }
            if (now.online) {
                showError(t("wizard.router.online", { name: created.name }));
                return false;
            }
            const res = await apiFetch(`/api/reverse/server/keys/${created.id}`, { method: "DELETE" });
            if (res.ok || res.status === 404) return true;
            showError(responseError(res, await readJson(res), t("tunnels.deleteFailed")));
        } catch {
            showError(t("tunnels.deleteFailed"));
        }
        return false;
    };

    // ── Step 2 ──
    const fetchAccounts = useCallback(async (tunnelId: number) => {
        try {
            const res = await apiFetch(`/api/reverse/server/${tunnelId}/usernames`);
            if (!res.ok) return;
            const data = await res.json();
            const list: Account[] = data?.usernames ?? (Array.isArray(data) ? data : (data?.results ?? []));
            setAccounts(list.map((u) => ({ id: u.id, username: u.username })));
        } catch (err) {
            console.error(err);
        }
    }, []);

    const addAccount = async (raw: string) => {
        const username = raw.trim();
        // 不合規則的名稱不送（欄位下面已經說了哪裡不行）。/ A refused name is not sent; the field already says why.
        if (accountNameProblem(username) !== null || !created) return;
        if (accounts.some((a) => a.username === username)) {
            showError(t("wizard.accounts.duplicate", { name: username }));
            return;
        }
        setAddingAccount(true);
        try {
            const res = await apiFetch(`/api/reverse/server/usernames`, {
                method: "POST",
                body: JSON.stringify({ reverse_server: created.id, username }),
            });
            if (res.ok) {
                setNewAccount("");
                await fetchAccounts(created.id);
            } else {
                showError(responseError(res, await readJson(res), t("wizard.addUserFailed")));
            }
        } finally {
            setAddingAccount(false);
        }
    };

    const removeAccount = async (account: Account) => {
        if (!created) return;
        try {
            const res = await apiFetch(`/api/reverse/server/usernames/${account.id}`, { method: "DELETE" });
            if (res.ok) {
                setChecks((c) => {
                    const rest = { ...c };
                    delete rest[account.username];
                    return rest;
                });
                await fetchAccounts(created.id);
            } else {
                showError(responseError(res, await readJson(res), t("wizard.removeUserFailed")));
            }
        } catch (err) {
            console.error(err);
        }
    };

    // ── Step 3 ──
    const fetchKeys = useCallback(async () => {
        setKeysLoading(true);
        try {
            const [uRes, sRes] = await Promise.all([apiFetch("/api/reverse/user/keys"), apiFetch("/api/reverse/service/keys")]);
            type RawKey = { id: number; host_friendly_name?: string; service?: string; key?: string; expired?: boolean };
            const toItems = (rows: RawKey[] | null, fallback: (n: number) => string): PublicKeyItem[] =>
                (rows ?? [])
                    // 到期的個人金鑰 Telepy 不會接受，不放進授權指令。/ Expired keys are refused, so leave them out.
                    .filter((r) => r.key && !r.expired)
                    .map((r, i) => ({ id: r.id, name: r.host_friendly_name || r.service || fallback(i + 1), key: (r.key ?? "").trim() }));
            if (uRes.ok) setUserKeys(toItems(await readJson<RawKey[]>(uRes), (n) => t("wizard.userKeyN", { n })));
            if (sRes.ok) setServiceKeys(toItems(await readJson<RawKey[]>(sRes), (n) => t("wizard.serviceKeyN", { n })));
        } catch (err) {
            console.error(err);
        } finally {
            setKeysLoading(false);
        }
    }, [t]);

    const toggleUserKey = (id: number) => {
        setExcludedUserKeys((prev) => {
            const next = new Set(prev);
            if (next.has(id)) next.delete(id);
            else next.add(id);
            return next;
        });
    };

    // 授權指令裡的服務金鑰 = 這條通道自己的那把（建立時後端給的）。/ The service key in the command is the tunnel's own.
    const serviceKeys = useMemo<PublicKeyItem[]>(
        () => (created?.serviceKey ? [{ id: 0, name: t("wizard.deviceKeyName"), key: created.serviceKey.trim() }] : fetchedServiceKeys),
        [created?.serviceKey, fetchedServiceKeys, t],
    );
    // 個人金鑰在裝置清單上（key_list = mine）時由 Telepy 自己裝，指令裡只放服務金鑰。
    // With key_list = "mine" Telepy installs the personal keys itself, so the command only carries the service key.
    const keysInstalledByTelepy = keyList === "mine" && userKeys.length > 0;
    const authorizedKeys = useMemo(
        () => [
            ...serviceKeys.map((k) => k.key),
            ...(keysInstalledByTelepy ? [] : userKeys.filter((k) => !excludedUserKeys.has(k.id)).map((k) => k.key)),
        ],
        [serviceKeys, userKeys, excludedUserKeys, keysInstalledByTelepy],
    );

    const markAuthorized = () => {
        setAuthorizedFor({ accounts: accounts.map((a) => a.username), keys: authorizedKeys.join("\n") });
        setStep(4);
    };
    const newSinceAuthorize = authorizedFor ? accounts.map((a) => a.username).filter((u) => !authorizedFor.accounts.includes(u)) : [];
    const keysChangedSinceAuthorize = !!authorizedFor && authorizedFor.keys !== authorizedKeys.join("\n");

    // Step 1 要知道我的金鑰（數量與公鑰）。/ Step 1 needs my keys (count and public keys).
    useEffect(() => {
        let cancelled = false;
        apiFetch("/api/reverse/user/keys")
            .then((res) => (res.ok ? readJson<{ host_friendly_name?: string; key?: string }[]>(res) : null))
            .then((rows) => {
                if (!cancelled) setMyKeys((rows ?? []).map((r) => ({ name: r.host_friendly_name ?? "", bare: bareKey(r.key ?? "") })));
            })
            .catch(() => {});
        return () => {
            cancelled = true;
        };
    }, []);

    useEffect(() => {
        if (!created) return;
        fetchAccounts(created.id);
        fetchKeys();
    }, [created, fetchAccounts, fetchKeys]);

    // ── Step 4 ──
    // autossh-service 以哪個帳號執行：預設第一個，帳號被刪掉時跟著換。
    // Which account runs the systemd service: the first one by default, re-picked when it is removed.
    useEffect(() => {
        if (accounts.length === 0) setServiceAccountId(null);
        else if (!accounts.some((a) => a.id === serviceAccountId)) setServiceAccountId(accounts[0].id);
    }, [accounts, serviceAccountId]);

    const needsAccount = method === "autossh-service";
    const scriptKey = `${method}|${sshPort}|${needsAccount ? serviceAccountId ?? "" : ""}|${effectiveTransport}`;
    const scriptReady = !!created && isPort(sshPort) && (!needsAccount || serviceAccountId !== null);

    const generateOneTime = useCallback(async () => {
        if (!created || !scriptReady) return;
        const key = scriptKey;
        setOneTime((m) => ({ ...m, [key]: { command: m[key]?.command ?? "", loading: true } }));
        try {
            const body: Record<string, unknown> = { server_id: created.id, ssh_port: Number(sshPort), script_type: method, transport: effectiveTransport };
            if (needsAccount && serviceAccountId !== null) body.username_id = serviceAccountId;
            const res = await apiFetch("/tunnels/server/script/one-time/token", { method: "POST", body: JSON.stringify(body) });
            const data = await readJson<{ url?: string; install_id?: string }>(res);
            if (!res.ok || !data?.url) throw new Error(responseError(res, data, t("scripts.generateUrlFailed")));
            setOneTime((m) => ({ ...m, [key]: { command: oneTimeCommand(method, data.url!, data.install_id ?? String(created.id)), loading: false } }));
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
        } catch (err: any) {
            setOneTime((m) => ({ ...m, [key]: { command: "", loading: false, error: err?.message || t("scripts.generateUrlFailed") } }));
        }
    }, [created, scriptReady, scriptKey, sshPort, method, needsAccount, serviceAccountId, effectiveTransport, t]);

    const loadScript = useCallback(async () => {
        if (!created || !scriptReady || scripts[scriptKey] !== undefined) return;
        const key = scriptKey;
        const params = new URLSearchParams();
        if (needsAccount && serviceAccountId !== null) params.set("username_id", String(serviceAccountId));
        if (effectiveTransport !== "ssh") params.set("transport", effectiveTransport);
        const qs = params.size ? `?${params.toString()}` : "";
        try {
            const res = await apiFetch(`/tunnels/server/script/${method}/${created.id}/${sshPort}${qs}`);
            const data = await readJson<{ script?: string }>(res);
            setScripts((m) => ({ ...m, [key]: res.ok ? (data?.script ?? "") : responseError(res, data, t("scripts.loadFailed")) }));
        } catch {
            setScripts((m) => ({ ...m, [key]: t("scripts.loadFailed") }));
        }
    }, [created, scriptReady, scripts, scriptKey, method, sshPort, needsAccount, serviceAccountId, effectiveTransport, t]);

    // 進到 Step 4 或換方式時自動產生一次性指令（每個組合一次；用過可按「新連結」再產生）。
    // 稍等一下再發：打埠號時不要每個按鍵都換一張 token。
    // Generate the one-liner when step 4 opens or the method changes (once per combination; "New link" re-issues it).
    // Debounced so typing a port doesn't mint a token per keystroke.
    useEffect(() => {
        if (step !== 4 || !scriptReady || oneTime[scriptKey]) return;
        const timer = setTimeout(generateOneTime, 350);
        return () => clearTimeout(timer);
    }, [step, scriptReady, scriptKey, oneTime, generateOneTime]);

    // ── Step 5 ──
    const checksRef = useRef(checks);
    useEffect(() => {
        checksRef.current = checks;
    }, [checks]);

    const checkLogin = useCallback(async (username: string) => {
        if (!created) return;
        setChecks((c) => ({ ...c, [username]: { state: "checking" } }));
        try {
            const res = await apiFetch(`/api/sftp/shell/${created.id}/${encodeURIComponent(username)}`);
            const data = await readJson<{ shell?: string }>(res);
            if (res.ok) {
                setChecks((c) => ({ ...c, [username]: { state: "ok", shell: data?.shell } }));
                // 通道通了：Tapi 出來恭喜一次（一個瀏覽器一次、找到 Tapi 之後才有）。/ The tunnel works: Tapi cheers once.
                summonTapi("tunnelUp");
            } else {
                const message = responseError(res, data, t("wizard.verify.loginFailed"));
                setChecks((c) => ({ ...c, [username]: { state: "fail", failure: classifyLoginError(message), message } }));
            }
        } catch {
            setChecks((c) => ({ ...c, [username]: { state: "fail", failure: "other", message: t("wizard.verify.loginFailed") } }));
        }
    }, [created, t]);

    const checkAll = useCallback(() => {
        accounts.forEach((a) => checkLogin(a.username));
    }, [accounts, checkLogin]);

    // 裝置一上線（或帳號清單變了）就自動檢查還沒通過的帳號。
    // As soon as the device is online (or the account list changes), check every account that has not passed yet.
    useEffect(() => {
        if (step !== 5 || !connected) return;
        accounts.forEach((a) => {
            const c = checksRef.current[a.username];
            if (!c || c.state === "idle" || (c.state === "fail" && c.failure === "offline")) checkLogin(a.username);
        });
    }, [step, connected, accounts, checkLogin]);

    useEffect(() => {
        if (step !== 5 || !created) return;
        let cancelled = false;
        (async () => {
            setConfigLoading(true);
            try {
                const res = await apiFetch(configPath(created.id));
                const data = await readJson<TunnelConfigData>(res);
                if (cancelled) return;
                const usable = res.ok && !!data?.config && !!data.server?.alias;
                setConfigData(usable ? data : null);
                setConfigProblem(usable ? null : res.ok ? "none" : "error");
                if (usable && data) reportPrefix(configRound, data.alias_prefix ?? "");
            } catch {
                if (!cancelled) {
                    setConfigData(null);
                    setConfigProblem("error");
                }
            } finally {
                if (!cancelled) setConfigLoading(false);
            }
        })();
        return () => {
            cancelled = true;
        };
    }, [step, created, accounts, configRound]);

    /** 存前綴，成功就用新的別名重讀設定。/ Save the prefix and read the config again with the new aliases. */
    const saveConfigPrefix = useCallback((prefix: string) => saveAliasPrefix(prefix, t("config.prefix.saveFailed")), [t]);

    const allLoginsOk = accounts.length > 0 && accounts.every((a) => checks[a.username]?.state === "ok");

    // 哪些「做過的步驟」因為後來的修改需要回去看。/ Finished steps that a later change sent back for another look.
    const review: Partial<Record<WizardStep, ReviewReason>> = {};
    if (newSinceAuthorize.length > 0) review[3] = { kind: "accountsAdded", names: newSinceAuthorize };
    else if (keysChangedSinceAuthorize) review[3] = { kind: "keysChanged" };
    if (everConnected && !connected) review[4] = { kind: "offline" };
    const unverified = accounts.map((a) => a.username).filter((u) => checks[u]?.state !== "ok");
    if (maxStep >= 5 && step !== 5 && Object.keys(checks).length > 0 && unverified.length > 0) review[5] = { kind: "unverified", names: unverified };

    // 貼上的是我自己的個人金鑰：可以（那台就是我平常用的電腦，同一把兩個身分），但先講清楚。
    // The pasted key is one of my personal keys: allowed (that device is the computer I work from), but said up front.
    const ownPersonalKey = keyCheck.kind === "valid" ? (myKeys?.find((k) => k.bare === bareKey(keyCheck.normalized))?.name ?? null) : null;

    return {
        step, maxStep, setStep, goTo,
        created, connected, everConnected, rttMs, review, discard,
        device: {
            sshKey, onKeyChange, keyCheck,
            hostName, onNameChange, typedName: nameTouched ? hostName.trim() : "",
            sshPort, onPortChange,
            errors: nameErrorAbout !== null && hostName.trim() !== nameErrorAbout ? { ...errors, name: undefined } : errors,
            creating, submitDevice,
            keyList, setKeyList, myKeyCount, ownPersonalKey,
        },
        accounts: {
            list: accounts, newAccount, setNewAccount, adding: addingAccount, add: addAccount, remove: removeAccount,
            suggestedFromKey: keyCheck.kind === "valid" ? keyCheck.comment : "",
        },
        keys: {
            serviceKeys, userKeys, loading: keysLoading, excludedUserKeys, toggleUserKey, authorizedKeys, keysInstalledByTelepy,
            deviceOs, setDeviceOs, markAuthorized, authorized: !!authorizedFor, newSinceAuthorize,
        },
        connect: {
            method, setMethod,
            transport: effectiveTransport, transportSupported,
            serviceAccountId, setServiceAccountId, needsAccount,
            sshPort, onPortChange, scriptReady,
            oneTime: oneTime[scriptKey] ?? null, generateOneTime,
            script: scripts[scriptKey], loadScript,
        },
        verify: { checks, checkLogin, checkAll, allLoginsOk, configData, configProblem, configLoading, saveConfigPrefix },
    };
}

export type CreateTunnelWizard = ReturnType<typeof useCreateTunnelWizard>;
