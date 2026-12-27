"use client";

/**
 * 主機面板的「指令」分頁：就地給出這台區網主機能用的指令，不必跳到指令速查頁——登入（含每段說明）、
 * 把它開著的服務轉到你電腦上、經跳板複製檔案；可切換「免設定」與「用 ssh config」。
 * The host panel's Commands tab: the commands for this LAN host right here — log in (with a breakdown),
 * forward its services to your computer, copy files through the jump — with or without an ssh config.
 */
import React, { useState } from "react";
import { Loader2 } from "lucide-react";
import { AnnotatedCommand, CommandBar, InlineCommand } from "@/components/cheatsheet/CommandView";
import { CodeBlock } from "@/components/ui/CodeBlock";
import { CopyButton } from "@/components/ui/CopyButton";
import { forwardCommand, shellCommand } from "@/lib/lanWeb";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Section } from "@/components/ui/section";
import { Segmented } from "@/components/ui/segmented";
import { useI18n } from "@/lib/i18n";
import { isValidPort, type ConnectMode, type ConnectTarget } from "@/lib/forwardRecipes";
import { forwardUrl, lanAlias, lanCopySegments, lanForwardSegments, lanSshConfig, lanSshSegments, serviceName, suggestLocalPort } from "@/lib/lanConnect";
import type { LanHost } from "@/types/lan";

function ForwardRow({ target, host, port, mode, tunnelName }: { target: ConnectTarget; host: LanHost; port: number; mode: ConnectMode; tunnelName: string }) {
    const { t } = useI18n();
    const local = suggestLocalPort(port);
    const url = forwardUrl(port, local);
    const name = serviceName(port);
    return (
        <li className="space-y-1">
            <p className="flex flex-wrap items-baseline gap-x-2 text-sm [overflow-wrap:anywhere]">
                <span className="font-mono text-foreground">{port}</span>
                {name && <span className="text-muted-foreground">{name}</span>}
                <span className="text-xs text-muted-foreground">→ {url ? t("network.cmd.forwardOpen", { url }) : t("network.cmd.forwardLocal", { port: local })}</span>
            </p>
            <InlineCommand segments={lanForwardSegments(target, host, port, local, mode)} />
            {/* 同一件事的 telepy CLI 版：自己挑本機 port、--open 打開瀏覽器。/ The same with the telepy CLI: picks the local port, --open opens the browser. */}
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <span className="shrink-0">{t("network.cmd.orCli")}</span>
                <code className="min-w-0 flex-1 font-mono text-foreground/80 [overflow-wrap:anywhere]">{forwardCommand(tunnelName, target.username, host.address, port)}</code>
                <CopyButton value={forwardCommand(tunnelName, target.username, host.address, port)} className="size-7" />
            </div>
        </li>
    );
}

/**
 * `own` = 裝置自己在聽的服務：只有「轉到你電腦上」（登入、跳板複製、ProxyJump 對裝置自己沒意義）。
 * `own` = the device's own services: forwarding only (logging in, copying through the jump and ProxyJump make no
 * sense for the device itself).
 */
export function LanCommands({ host, target, login, tunnelName, deviceUser = null, own = false }: { host: LanHost; target: ConnectTarget | null; login: string; tunnelName: string; deviceUser?: string | null; own?: boolean }) {
    const { t, tn } = useI18n();
    const [mode, setMode] = useState<ConnectMode>("direct");
    const [upload, setUpload] = useState(true);
    const [localPath, setLocalPath] = useState("./file");
    const [remotePath, setRemotePath] = useState("~/");
    const [otherPort, setOtherPort] = useState("");

    if (!target) return <Loader2 size={16} className="animate-spin text-muted-foreground" aria-label={t("common.loading")} />;

    const ports = own ? host.open_ports : host.open_ports.filter((p) => p !== host.ssh_port);
    const extra = isValidPort(otherPort.trim()) ? Number(otherPort.trim()) : null;
    const login1 = lanSshSegments(target, host, login, mode);
    // 同一件事的 telepy CLI 版。登入帳號還沒填好（空的）就不給：少了它 CLI 會改用存的那個，跟你正在打的不一樣。裝置的
    // 帳號是面板上選的那一個（`deviceUser`；沒有就只寫通道），不看 `target.username`：那個欄位在還不知道時是佔位字。
    // The same with the telepy CLI. Not while the login is still empty: without it the CLI would use the saved one,
    // which is not what is being typed. The device account is the one chosen in the panel (`deviceUser`; none = the
    // tunnel alone), not `target.username`, which holds a stand-in while it is not known.
    // 通道名稱裡有 `/` 的（很舊的名稱）也不給：CLI 會把整個字讀成那台裝置本身。
    // Nor for a tunnel with a `/` in its name (a very old name): the CLI would read the whole word as that device itself.
    // 裝置帳號裡有 `/` 的一樣：斜線留給主機，寫出來的字 CLI 不收。/ The same for a device account with a `/` in it: the slash is the host's, and the CLI would not take the word.
    const shell = login && !tunnelName.includes("/") && !(deviceUser ?? "").includes("/") ? shellCommand(tunnelName, deviceUser || null, host.address, host.ssh_port, login) : null;

    return (
        // 依面板自己的寬度排（旁邊有樹時面板只有 34rem，看視窗寬度的 sm: 會排錯）。
        // Laid out by the panel's own width (beside the tree it is only 34rem, so viewport breakpoints guess wrong).
        <div className="@container min-w-0 space-y-5">
            <div className="space-y-1.5">
                <Segmented
                    options={[
                        { value: "direct" as const, label: t("network.cmd.modeDirect") },
                        { value: "alias" as const, label: t("network.cmd.modeAlias") },
                    ]}
                    value={mode}
                    onChange={setMode}
                    kind="toggle"
                    size="sm"
                />
                <p className="text-xs text-muted-foreground">
                    {mode === "direct"
                        ? t("network.oneLinerHint")
                        : tn("network.configHint", { alias: <code className="font-mono">{target.alias}</code> })}
                </p>
            </div>

            {!own && (
            <Section wrapTitle title={t("network.cmd.loginTitle")}>
                <CommandBar segments={login1} />
                <details className="group min-w-0">
                    <summary className="cursor-pointer text-xs text-primary hover:underline">{t("network.cmd.breakdown")}</summary>
                    <div className="mt-2 min-w-0"><AnnotatedCommand segments={login1} /></div>
                </details>
                {shell && (
                    <div className="flex items-center gap-1.5 text-xs text-muted-foreground" data-shell-cli>
                        <span className="shrink-0">{t("network.cmd.orCli")}</span>
                        <code className="min-w-0 flex-1 font-mono text-foreground/80 [overflow-wrap:anywhere]">{shell}</code>
                        <CopyButton value={shell} className="size-7" />
                    </div>
                )}
            </Section>
            )}

            <Section wrapTitle title={t("network.cmd.forwardTitle")} description={t("network.cmd.forwardHint")}>
                {ports.length > 0 && (
                    <ul className="space-y-3">
                        {ports.map((p) => <ForwardRow key={p} target={target} host={host} port={p} mode={mode} tunnelName={tunnelName} />)}
                    </ul>
                )}
                <div className="mt-3 space-y-2">
                    <Label htmlFor="lan-other-port" className="text-xs text-muted-foreground">
                        {ports.length ? t("network.cmd.otherPort") : t("network.cmd.noPorts")}
                    </Label>
                    <Input id="lan-other-port" inputMode="numeric" value={otherPort} onChange={(e) => setOtherPort(e.target.value)} placeholder="8080" className="h-8 w-32 font-mono" />
                    {extra && <ul><ForwardRow target={target} host={host} port={extra} mode={mode} tunnelName={tunnelName} /></ul>}
                </div>
            </Section>

            {!own && (
            <Section wrapTitle title={t("network.cmd.copyTitle")}>
                <div className="grid grid-cols-[minmax(0,1fr)] gap-3 @lg:grid-cols-[auto_minmax(0,1fr)_minmax(0,1fr)] @lg:items-end">
                    <Segmented
                        options={[
                            { value: "up" as const, label: t("sheet.field.upload") },
                            { value: "down" as const, label: t("sheet.field.download") },
                        ]}
                        value={upload ? "up" : "down"}
                        onChange={(v) => setUpload(v === "up")}
                        kind="toggle"
                        size="sm"
                    />
                    <div className="space-y-1">
                        <Label htmlFor="lan-copy-local" className="text-xs text-muted-foreground">{t("sheet.field.localPath")}</Label>
                        <Input id="lan-copy-local" value={localPath} onChange={(e) => setLocalPath(e.target.value)} className="h-8 font-mono" spellCheck={false} />
                    </div>
                    <div className="space-y-1">
                        <Label htmlFor="lan-copy-remote" className="text-xs text-muted-foreground">{t("sheet.field.remotePath")}</Label>
                        <Input id="lan-copy-remote" value={remotePath} onChange={(e) => setRemotePath(e.target.value)} className="h-8 font-mono" spellCheck={false} />
                    </div>
                </div>
                <div className="mt-3"><CommandBar segments={lanCopySegments(target, host, login, mode, upload, localPath, remotePath)} /></div>
            </Section>
            )}

            {mode === "alias" && !own && (
                <Section wrapTitle title={t("network.configTitle")}>
                    <CodeBlock language="ssh" value={lanSshConfig(target.alias, host, login)} />
                    <p className="text-xs text-muted-foreground">
                        {tn("network.configThen", { command: <code className="font-mono">ssh {lanAlias(target.alias, host)}</code> })}
                    </p>
                    <p className="text-xs text-muted-foreground" data-config-depends>
                        {tn("network.configDepends", { alias: <code className="font-mono">{target.alias}</code> })}
                    </p>
                </Section>
            )}
        </div>
    );
}
