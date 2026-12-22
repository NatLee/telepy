"use client";

/**
 * 「通道要在哪裡執行？」：六格（像素圖示 + 名稱 + 一句話），底下只問那一格真的要決定的事：Linux / macOS 問 sudo、Docker 問
 * 直接跑還是 Compose，OpenWrt 與 Windows 沒有要選的，只說在哪裡貼。表單與「變更」共用。
 * "Where will the tunnel run?": six tiles (pixel icon, name, one line), and under them only what that one leaves to
 * decide: sudo on Linux / macOS, a plain container or Compose for Docker, nothing on OpenWrt and Windows, which only say
 * where to paste. Shared by the form and by Change on the command.
 */
import React from "react";
import { Check, ListChecks } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { JOIN_DEVICES, asksSudo, type JoinChoice, type JoinDevice } from "@/lib/joinDevice";
import type { TranslationKey } from "@/locales/en";
import { Code, Disclosure } from "./CreateWizardSteps/parts";
import { PLATFORM_NAME, PlatformIcon } from "./DevicePlatform";

const ABOUT: Record<JoinDevice, TranslationKey> = {
    linux: "join.where.linux",
    macos: "join.where.macos",
    openwrt: "join.where.openwrt",
    windows: "join.where.windows",
    docker: "join.where.docker",
    unix: "join.where.unix",
};

/** 這一格沒有要選的，但貼之前該知道的事。/ What to know before pasting, where there is nothing to choose. */
const NOTE: Partial<Record<JoinDevice, TranslationKey>> = {
    macos: "join.where.macosNote",
    openwrt: "join.openwrtHint",
    windows: "join.where.windowsNote",
    docker: "join.where.dockerNote",
    unix: "join.where.unixNote",
};

const NEEDS: Record<JoinDevice, TranslationKey> = {
    linux: "platforms.needs.linux",
    macos: "platforms.needs.macos",
    openwrt: "platforms.needs.openwrt",
    windows: "platforms.needs.windows",
    docker: "platforms.needs.docker",
    unix: "platforms.needs.unix",
};

/** 卡片裡的單選格共用的樣子：選到的是橘框淡底，鍵盤焦點有外框。/ The look every choice here shares. */
export const CHOICE = "flex cursor-pointer gap-2.5 rounded-xl border border-border transition-colors hover:bg-muted/40 has-[:checked]:border-primary/60 has-[:checked]:bg-primary/6 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring/60";

/** 兩個選項並排，每個一句說明。/ Two options side by side, each with one line about it. */
function Pair<T extends string>({ name, title, value, onChange, options }: { name: string; title: string; value: T; onChange: (v: T) => void; options: { value: T; label: string; about: string }[] }) {
    return (
        <fieldset className="min-w-0 space-y-2">
            <legend className="text-sm text-foreground">{title}</legend>
            <div className="grid gap-2 @md:grid-cols-2">
                {options.map((o) => (
                    <label key={o.value} className={cn(CHOICE, "items-start px-3 py-2.5")}>
                        <input type="radio" name={name} value={o.value} checked={value === o.value} onChange={() => onChange(o.value)} className="mt-0.5 size-4 shrink-0 accent-primary" />
                        <span className="min-w-0">
                            <span className="block text-sm text-foreground">{o.label}</span>
                            <span className="block text-xs leading-relaxed text-muted-foreground">{o.about}</span>
                        </span>
                    </label>
                ))}
            </div>
        </fieldset>
    );
}

export function JoinDevicePicker({ choice, onChange }: { choice: JoinChoice; onChange: (c: JoinChoice) => void }) {
    const { t, tn } = useI18n();
    const { device } = choice;
    const note = NOTE[device];
    return (
        <div className="@container space-y-4">
            <fieldset className="min-w-0 space-y-2">
                <legend className="text-sm text-foreground">{t("join.where.title")}</legend>
                <div className="grid grid-cols-1 gap-2 @[17rem]:grid-cols-2 @lg:grid-cols-3">
                    {JOIN_DEVICES.map((d) => (
                        <label key={d} className={cn(CHOICE, "relative items-center px-3 py-2.5")}>
                            <input type="radio" name="join-device" value={d} checked={device === d} onChange={() => onChange({ ...choice, device: d })} className="peer sr-only" />
                            <PlatformIcon id={d} size={30} />
                            <span className="min-w-0 flex-1">
                                <span className="block text-sm leading-snug text-foreground">{d === "docker" ? "Docker / Compose" : t(PLATFORM_NAME[d])}</span>
                                <span className="hidden text-xs leading-snug text-muted-foreground @sm:block">{t(ABOUT[d])}</span>
                            </span>
                            {/* 掛在角上，不佔名稱的位置（360 px 的「Windows」會被擠到）。/ On the corner, taking no room from the name. */}
                            <Check size={18} strokeWidth={3} className="absolute -top-1.5 -right-1.5 hidden rounded-full bg-primary p-1 text-primary-foreground peer-checked:block" aria-hidden />
                        </label>
                    ))}
                </div>
            </fieldset>

            {device === "docker" && (
                <Pair
                    name="join-container"
                    title={t("join.where.containerTitle")}
                    value={choice.container}
                    onChange={(container) => onChange({ ...choice, container })}
                    options={[
                        { value: "docker", label: "Docker", about: t("join.where.containerDocker") },
                        { value: "compose", label: "Docker Compose", about: t("join.where.containerCompose") },
                    ]}
                />
            )}
            {asksSudo(device) && (
                <Pair
                    name="join-sudo"
                    title={t("join.sudoLabel")}
                    value={choice.sudo ? "sudo" : "user"}
                    onChange={(v) => onChange({ ...choice, sudo: v === "sudo" })}
                    options={[
                        { value: "sudo", label: t("join.withSudo"), about: t("join.withSudoHint") },
                        { value: "user", label: t("join.withoutSudo"), about: t("join.withoutSudoHint") },
                    ]}
                />
            )}
            {note && <p className="text-xs leading-relaxed text-muted-foreground">{t(note)}</p>}
            <Disclosure key={device} title={t("join.where.needs")} icon={<ListChecks size={15} />}>
                <div className="space-y-2 text-xs leading-relaxed text-muted-foreground">
                    <p>{t(NEEDS[device])}</p>
                    {device === "openwrt" && <p>{tn("join.openwrtTls", { cmd: <Code className="break-words">opkg update &amp;&amp; opkg install ca-bundle libustream-openssl</Code> })}</p>}
                </div>
            </Disclosure>
        </div>
    );
}
