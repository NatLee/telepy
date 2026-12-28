"use client";

/**
 * 遠端桌面頁的連線表單：由上往下是「連到哪裡」（裝置、帳號、桌面、協定、埠）→「登入桌面」→ 連線；畫質、剪貼簿、聲音、
 * 顯示在右欄，都有預設值、存在帳號上。骨架與終端機頁共用（components/flow/ConnectForm）。RustDesk 的準備清單與「用 app」
 * 的長指令放在連線按鈕下面。
 * The remote desktop page's connect form, read downwards: connect to (device, account, desktop, protocol, port) → sign
 * in → connect; quality, clipboard, sound and display are the column on the right, all with defaults and saved on the
 * account. The frame is shared with the terminal page (components/flow/ConnectForm). RustDesk's checklist and the long
 * native-app command sit below the button.
 */
import React, { useEffect, useState } from "react";
import Link from "next/link";
import { CheckCircle2, ChevronDown, ExternalLink, KeyRound, Loader2, Monitor, RefreshCw, ScreenShare, Settings2, Waypoints, XCircle } from "lucide-react";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Field } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { SelectBox } from "@/components/ui/select-box";
import { Segmented } from "@/components/ui/segmented";
import { ConnectForm, ConnectGroup, DeviceFields } from "@/components/flow/ConnectForm";
import { loadGuacamole } from "@/components/desktop/DesktopViewer";
import { SCALE_LABEL } from "@/components/desktop/DisplaySettings";
import { RustDeskSetup } from "@/components/desktop/RustDeskSetup";
import { openPreferences } from "@/components/layout/UserPreferencesModal";
import { CommandBar } from "@/components/cheatsheet/CommandView";
import type { useDesktopPage } from "@/hooks/useDesktopPage";
import { CLIPBOARD_LABEL, CLIPBOARD_VALUES, clipboardAllowed, desktopPorts, isValidPort, isWslKernel, QUALITY_HINT, QUALITY_LABEL, QUALITY_VALUES, RUSTDESK_PORT, soundAvailable, type ClipboardPolicy, type DesktopMode } from "@/lib/desktop";
import { followsWindow, sizeLabel } from "@/lib/desktopDisplay";
import { isMacPlatform } from "@/lib/desktopSound";
import { buildSegments } from "@/lib/forwardRecipes";
import { useI18n } from "@/lib/i18n";
import { hostName } from "@/lib/lanConnect";
import { loadRustDeskCore } from "@/lib/rustdesk";
import { setupStatus, tunnelProblem } from "@/lib/rustdeskSetup";
import { cn } from "@/lib/utils";
import type { TranslationKey } from "@/locales/en";

const MODE_LABEL: Record<DesktopMode, string> = { rdp: "RDP", vnc: "VNC", rustdesk: "RustDesk" };

type PageState = ReturnType<typeof useDesktopPage>["state"];
type PageActions = ReturnType<typeof useDesktopPage>["actions"];

/** 縮放那一項的字：「符合視窗」或百分比。/ The scale choice in words, or its percentage. */
function scaleText(t: ReturnType<typeof useI18n>["t"], display: PageState["display"]): string {
    return display.scale === "custom" ? `${display.percent}%` : t(SCALE_LABEL[display.scale]);
}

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
            <Segmented options={options} value={clipboard.effective} onChange={(v) => void actions.setClipboard(v)} fullWidth size="sm" aria-label={t("desktop.field.clipboard")} />
        </Field>
    );
}

/** 哪個桌面：目標、協定、埠。/ Which desktop: target, protocol and port. */
function DesktopFields({ state, actions, onCompare }: { state: PageState; actions: PageActions; onCompare: () => void }) {
    const { t } = useI18n();
    const { tunnel, host, form, isRustDesk } = state;
    const portOk = isValidPort(form.port);
    const protocols: { value: DesktopMode; label: string }[] = [
        { value: "rdp", label: t("desktop.protocol.rdp") },
        { value: "vnc", label: t("desktop.protocol.vnc") },
        { value: "rustdesk", label: t("desktop.protocol.rustdesk") },
    ];
    return (
        <>
            <Field
                id="desk-target"
                label={t("desktop.field.target")}
                hint={tunnel && tunnel.hosts.length === 0 ? (
                    <Link className="inline-flex items-center gap-1 text-primary underline-offset-2 hover:underline" href={`/tunnels/network?tunnel=${tunnel.id}`}>
                        <Waypoints size={12} aria-hidden /> {t("desktop.findLan")}
                    </Link>
                ) : undefined}
            >
                <SelectBox value={host ? String(host.id) : ""} onValueChange={(v) => actions.setHost(v ? Number(v) : null)} disabled={!tunnel} wrapValue className="h-auto min-h-9">
                    <option value="">{t("desktop.target.device")}</option>
                    {tunnel?.hosts.map((h) => {
                        const seen = desktopPorts(h.open_ports).map((d) => `${MODE_LABEL[d.protocol]} ${d.port}`).join(", ");
                        return (
                            <option key={h.id} value={h.id}>
                                {hostName(h)}{hostName(h) !== h.address ? ` (${h.address})` : ""}{seen ? ` · ${seen}` : ""}
                            </option>
                        );
                    })}
                </SelectBox>
            </Field>
            <div className="space-y-1.5">
                <div className="grid grid-cols-[minmax(0,1fr)] gap-4 @lg:grid-cols-[minmax(0,1fr)_8rem]">
                    <Field label={t("desktop.field.protocol")}>
                        <Segmented options={protocols} value={form.protocol} onChange={actions.setProtocol} wrap className="flex w-full [&>button]:flex-auto @max-lg:[&>button]:px-1.5" aria-label={t("desktop.field.protocol")} />
                    </Field>
                    <Field id="desk-port" label={t("desktop.field.port")}>
                        <Input inputMode="numeric" value={form.port} onChange={(e) => actions.update({ port: e.target.value.replace(/[^\d]/g, "") })} aria-invalid={!portOk} aria-describedby="desk-port-note" className="font-mono" />
                    </Field>
                </div>
                <p id="desk-port-note" className={cn("text-xs leading-relaxed", portOk ? "text-muted-foreground" : "text-destructive")}>
                    {portOk ? t(isRustDesk ? "desktop.field.rustdeskPortHint" : "desktop.field.portHint") : t("desktop.field.portInvalid")}{" "}
                    <button type="button" onClick={onCompare} className="text-primary underline-offset-2 hover:underline">{t("desktop.ways.hint")}</button>
                </p>
            </div>
        </>
    );
}

/** 用哪一組登入：存過的，或自己輸入（RDP 帳密 + 網域、VNC 帳密、RustDesk 只有密碼）。/ Which login: a saved one, or typed in (RustDesk takes a password only). */
function LoginFields({ state, actions }: { state: PageState; actions: PageActions }) {
    const { t, tn } = useI18n();
    const { tunnel, host, form, savedLogins, savedLogin, isRustDesk } = state;
    const rdp = form.protocol === "rdp";
    const where = host ? host.address : tunnel?.name ?? "";
    return (
        <>
            {savedLogins.length > 0 && (
                <Field label={t("desktop.field.saved")} hint={savedLogin ? t(isRustDesk ? "desktop.field.savedHintRd" : "desktop.field.savedHint") : undefined}>
                    <SelectBox value={form.savedId ? String(form.savedId) : ""} onValueChange={(v) => actions.update({ savedId: v ? Number(v) : null })}>
                        <option value="">{t("desktop.field.savedNone")}</option>
                        {savedLogins.map((c) => (
                            <option key={c.id} value={c.id}>{c.label}{c.login ? ` (${c.login})` : ""}</option>
                        ))}
                    </SelectBox>
                </Field>
            )}
            {savedLogin ? (
                <div className="flex flex-col justify-center gap-2 rounded-md border border-border bg-surface px-3 py-2.5 text-sm">
                    <span className="flex flex-wrap items-center gap-2 text-foreground">
                        <KeyRound size={15} className="text-muted-foreground" aria-hidden />
                        <span>
                            {isRustDesk
                                ? tn("desktop.savedUsesRd", { label: <strong>{savedLogin.label}</strong> })
                                : tn("desktop.savedUses", { label: <strong>{savedLogin.label}</strong>, login: <code className="font-mono text-xs">{savedLogin.login || "—"}{savedLogin.domain ? ` @ ${savedLogin.domain}` : ""}</code> })}
                        </span>
                    </span>
                    <span className="text-xs text-muted-foreground">{t(isRustDesk ? "desktop.savedNoteRd" : "desktop.savedNote")}</span>
                    <button type="button" onClick={() => void actions.forgetSaved(savedLogin.id)} className="self-start text-xs text-destructive underline-offset-2 hover:underline">
                        {t("desktop.savedForget")}
                    </button>
                </div>
            ) : (
                <>
                    <div className={cn("grid grid-cols-[minmax(0,1fr)] gap-4", !isRustDesk && "@lg:grid-cols-2", rdp && "@2xl:grid-cols-3")}>
                        {!isRustDesk && (
                            <Field label={t(rdp ? "desktop.field.login" : "desktop.field.loginVnc")} addon={rdp ? undefined : t("common.optional")}>
                                <Input value={form.login} onChange={(e) => actions.update({ login: e.target.value })} autoComplete="off" autoCapitalize="off" spellCheck={false} />
                            </Field>
                        )}
                        <Field label={t(isRustDesk ? "desktop.field.rdPassword" : "desktop.field.password")} hint={isRustDesk ? t("desktop.field.rdPasswordHint") : undefined}>
                            <Input type="password" value={form.password} onChange={(e) => actions.update({ password: e.target.value })} autoComplete="off" />
                        </Field>
                        {rdp && (
                            <Field label={t("desktop.field.domain")} addon={t("common.optional")}>
                                <Input value={form.domain} onChange={(e) => actions.update({ domain: e.target.value })} autoComplete="off" autoCapitalize="off" spellCheck={false} />
                            </Field>
                        )}
                    </div>
                    <label className="flex items-start gap-2 text-sm text-foreground">
                        <input type="checkbox" className="mt-1 size-4 accent-primary" checked={form.save} onChange={(e) => actions.update({ save: e.target.checked })} />
                        <span>
                            {t("desktop.saveLogin")}
                            {/* 沒勾 = 密碼不留；勾了 = 存在哪、誰能用。/ Unticked: the password is not kept. Ticked: where it is kept and who can use it. */}
                            <span className="block text-xs text-muted-foreground">{t(form.save || isRustDesk ? (isRustDesk ? "desktop.saveLoginHintRd" : "desktop.saveLoginHint") : "desktop.credentialsNote")}</span>
                        </span>
                    </label>
                    {form.save && (
                        <Field label={t("desktop.saveLabel")} addon={t("common.optional")}>
                            <Input value={form.saveLabel} onChange={(e) => actions.update({ saveLabel: e.target.value })} placeholder={`${isRustDesk ? "RustDesk" : form.login || form.protocol.toUpperCase()}@${where}`} maxLength={100} />
                        </Field>
                    )}
                </>
            )}
        </>
    );
}

/** 右欄：畫質、剪貼簿、聲音、顯示。都有預設、都存在帳號上。/ The settings column: quality, clipboard, sound, display; all have defaults and live on the account. */
function DesktopSettingsFields({ state, actions }: { state: PageState; actions: PageActions }) {
    const { t } = useI18n();
    const { form, quality, isRustDesk } = state;
    return (
        <>
            <Field label={t("desktop.field.quality")} hint={isRustDesk ? t("desktop.rustdesk.qualityHint") : t(QUALITY_HINT[quality])}>
                <Segmented options={QUALITY_VALUES.map((value) => ({ value, label: t(QUALITY_LABEL[value]) }))} value={quality} onChange={actions.setQuality} fullWidth size="sm" aria-label={t("desktop.field.quality")} />
            </Field>
            <ClipboardField state={state} actions={actions} rustdesk={isRustDesk} />
            {soundAvailable(form.protocol) && (
                <Field label={t("desktop.field.sound")} hint={t(isRustDesk ? "desktop.sound.hintRd" : "desktop.sound.hintRdp")}>
                    <Switch checked={state.audio} onCheckedChange={(on) => actions.setAudio(on)} size="sm">{state.audio ? t("desktop.sound.on") : t("desktop.sound.off")}</Switch>
                </Field>
            )}
            <DisplayField state={state} />
        </>
    );
}

export function DesktopConnectForm({ state, actions, onInfo, onCompare }: { state: PageState; actions: PageActions; onInfo: () => void; onCompare: () => void }) {
    const { t } = useI18n();
    const { tunnels, loading, tunnel, host, online, form, phase, failure, canConnect, address, quality, isRustDesk } = state;
    const busy = phase === "starting";
    // 預熱畫面元件的 chunk（與填表並行）；RustDesk 是 vendored 的核心。/ Warm up the viewer chunk (the RustDesk core in that mode).
    useEffect(() => { void (isRustDesk ? loadRustDeskCore() : loadGuacamole()).catch(() => undefined); }, [isRustDesk]);

    if (loading) return <div className="rounded-xl border border-border bg-card p-8 text-center text-sm text-muted-foreground shadow-card">{t("common.loading")}</div>;
    if (tunnels.length === 0) return null;

    const noAccounts = !!tunnel && tunnel.usernames.length === 0;
    const failed = failure && phase === "failed";
    // 對 WSL 裝置本身開 RDP：先說 127.0.0.1 在 WSL 裡指的是什麼（不等到連線失敗）。/ RDP to a WSL device itself: explain 127.0.0.1 up front.
    const wslRdp = form.protocol === "rdp" && !host && isWslKernel(tunnel?.endpoint?.facts?.kernel);
    const port = isValidPort(form.port) ? form.port : "?";
    const notices = (failed || (tunnel && !online) || noAccounts || wslRdp) && (
        <div className="space-y-3">
            {failed && (
                <Callout tone="danger">
                    <p>{t(failure.key, failure.vars)}</p>
                    {failure.hint && <p className="mt-1.5">{t(failure.hint.key, failure.hint.vars)}</p>}
                    <button type="button" onClick={onInfo} className="mt-1 text-sm text-destructive underline underline-offset-2">
                        {t("desktop.showWhere")}
                    </button>
                </Callout>
            )}
            {tunnel && !online && <Callout tone="warning">{t("desktop.offline", { name: tunnel.name })}</Callout>}
            {noAccounts && tunnel && <Callout tone="warning">{t(isRustDesk ? "desktop.rustdesk.noAccounts" : "desktop.noAccounts", { name: tunnel.name })}</Callout>}
            {wslRdp && !failed && <Callout tone="info" title={t("desktop.wsl.title")}>{t("desktop.wsl.body")}</Callout>}
        </div>
    );
    const summary = [
        t(QUALITY_LABEL[quality]),
        `${t("desktop.field.clipboard")} ${t(CLIPBOARD_LABEL[state.clipboard.effective])}`,
        ...(soundAvailable(form.protocol) ? [t(state.audio ? "desktop.sound.on" : "desktop.sound.off")] : []),
        scaleText(t, state.display),
    ].join(" · ");

    return (
        <ConnectForm
            path={{
                tunnel,
                online,
                rtt: tunnel?.rtt_ms,
                hop: t(host ? "desktop.flow.linkLan" : "desktop.flow.linkLocal", { port }),
                target: { icon: Monitor, title: host ? hostName(host) : t("desktop.flow.deviceDesktop") },
                summary: t("desktop.pathSummary", { device: tunnel?.name ?? "—", target: host ? address : t("desktop.targetDeviceShort", { address }) }),
            }}
            onSubmit={() => { if (canConnect) void actions.connect(); }}
            notices={notices}
            action={
                <Button type="submit" disabled={!canConnect || busy} className="max-sm:w-full sm:min-w-40">
                    <ScreenShare size={16} /> {busy ? t("desktop.connecting") : isRustDesk ? t("desktop.rustdesk.connectBrowser") : t("desktop.connect")}
                </Button>
            }
            after={isRustDesk ? <RustDeskPanel state={state} actions={actions} /> : undefined}
            settings={{ title: t("desktop.settings.title"), hint: t("desktop.settings.hint"), summary, body: <DesktopSettingsFields state={state} actions={actions} /> }}
        >
            <ConnectGroup title={t("connect.where")}>
                <DeviceFields tunnels={tunnels} tunnel={tunnel} onTunnel={actions.setTunnel} account={form.account} onAccount={(account) => actions.update({ account })} accountHint={t("desktop.field.accountHint")} idPrefix="desk" />
                <DesktopFields state={state} actions={actions} onCompare={onCompare} />
            </ConnectGroup>
            <ConnectGroup title={t("desktop.signIn")}>
                <LoginFields state={state} actions={actions} />
            </ConnectGroup>
        </ConnectForm>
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
    const scale = scaleText(t, display);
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
