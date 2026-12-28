/**
 * 新增金鑰，分兩步（左側步驟分頁；兩步疊在同一格，視窗的高度由比較高的那一步決定、只長不縮）：
 * ① 金鑰——貼上公鑰（即時顯示類型 / 位元數 / SHA256 指紋與強度警告）、名稱（預設用金鑰的註解）、到期（`KeyExpiryField`：
 *    有明講的「不到期」並說明風險）；說明與金鑰群組收在「更多選項」。
 * ② 放到裝置（選填）——勾要裝的裝置；可搜尋、全選，清單翻頁時保留整頁高度（`PageHold`），所以視窗不會跟著變高變矮。
 * 以前這些全擠在一頁，裝置清單翻到筆數少的那頁時整個視窗會縮。沒有任何裝置、或是 `telepy keys add` 開的（它自己會接著
 * 放到裝置）時只有第 ① 步，是一般的小視窗。
 * `initial` = 網址帶來的公鑰與名稱（`telepy keys add`），`fromCli` 時先提醒：只加自己剛在終端機要加的那把，並對照指紋。
 * Add a key in two steps (step tabs in the side rail; both steps share one grid cell, so the taller one sets the
 * dialog's height, which grows but never shrinks):
 * ① The key — paste the public key (type, size, SHA256 fingerprint and strength warnings appear at once), a name (the
 *    key's comment by default) and the expiry (`KeyExpiryField`: "never" in its own words, with what it risks);
 *    description and key group sit behind "More options".
 * ② Put it on devices (optional) — tick devices; search, select all, and the list keeps a whole page's height while
 *    paging (`PageHold`), so the dialog never changes size.
 * All of it used to share one page, and the dialog shrank on the device list's shorter last page. With no devices at
 * all, or when `telepy keys add` opened it (telepy places the key itself afterwards), there is only step ①, in an
 * ordinary small dialog.
 * `initial` = a key and name from the URL (`telepy keys add`); with `fromCli` it first says to add only the key you
 * just asked for in your terminal and to compare the fingerprint.
 */
import { useShownSelection } from "@/hooks/useShownSelection";
import { SelectionGone } from "@/components/ui/selection-gone";
import React, { useEffect, useMemo, useState } from "react";
import { ArrowLeft, ArrowRight, ChevronDown, HardDrive, KeyRound, Layers, Loader2, Terminal } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Field } from "@/components/ui/field";
import { Textarea } from "@/components/ui/textarea";
import { Callout } from "@/components/ui/callout";
import { HeightHold, PageHold } from "@/components/ui/page-hold";
import { cn } from "@/lib/utils";
import { StepTabs, type StepTab } from "@/components/ui/step-tabs";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";
import { fingerprint, keyProblem, parsePublicKey, type KeyProblem } from "@/lib/sshKeys";
import { defaultKeyExpiry, keyExpiryChoices, keyExpiryValue, type KeyExpiryChoice, type KeyLimits } from "@/lib/keyExpiry";
import type { KeyDevice } from "@/types/keys";
import type { KeyGroup, TunnelGroup } from "@/types/groups";
import { groupBringsTo } from "@/lib/groups";
import type { AddRequest, NewKey } from "@/hooks/useKeysPage";
import { KeyTypeBadge } from "./KeyList";
import { OnlineDot } from "./DeviceMatrix";
import { DeviceFilterBar, DeviceFilterFooter, useDeviceFilter } from "./DeviceFilter";
import { KeyExpiryField } from "./KeyExpiryField";
import { CommandChip } from "./CommandChip";
import { KeyGroupsPick } from "./KeyGroupsPick";

const PROBLEM: Record<KeyProblem, TranslationKey> = {
    invalid: "keys.problem.invalid",
    multiline: "keys.problem.multiline",
    dsa: "keys.problem.dsa",
    rsaShort: "keys.problem.rsaShort",
};

type AddStep = "key" | "devices";

const PANEL = "min-w-0 [grid-area:1/1]";
const HIDDEN = "invisible max-sm:hidden";

interface AddKeyProps {
    onClose: () => void;
    devices: KeyDevice[];
    /** 我的金鑰群組（有的話可以直接放進去）。/ My key groups (the new key can go straight into one). */
    keyGroups?: KeyGroup[];
    /** 金鑰群組讀到了沒。/ Whether the key groups were read. */
    keyGroupsLoaded?: boolean;
    /** 我的通道群組（算金鑰群組會到哪裡）。/ My tunnel groups (to work out where a key group reaches). */
    tunnelGroups?: TunnelGroup[];
    /** 先填好的公鑰與名稱（網址的 `?add=`）。/ A key and name to start from (the URL's `?add=`). */
    initial?: AddRequest | null;
    /** 站台對金鑰效期的規則（null = 還沒讀到）。/ The site's rule for key lifetimes (null = not read yet). */
    limits?: KeyLimits | null;
    onSubmit: (k: NewKey) => Promise<boolean>;
}

export function AddKeyModal({ isOpen, ...props }: AddKeyProps & { isOpen: boolean }) {
    // 打開才掛上表單：每次打開都是一份新的（上一次貼的公鑰、勾的裝置不會留著）。
    // The form mounts only while open: every opening starts fresh (no key or ticks left from last time).
    return isOpen ? <AddKeyForm {...props} /> : <Modal isOpen={false} onClose={props.onClose} title="" />;
}

function AddKeyForm({ onClose, devices, keyGroups = [], keyGroupsLoaded = true, tunnelGroups = [], initial = null, limits = null, onSubmit }: AddKeyProps) {
    const { t } = useI18n();
    const [key, setKey] = useState(initial?.key ?? "");
    // null = 還沒改過，名稱跟著金鑰註解。/ null = untouched: the name follows the key comment.
    const [nameInput, setNameInput] = useState<string | null>(initial?.name || null);
    const [description, setDescription] = useState("");
    const [deviceIds, setDeviceIds] = useState<number[]>([]);
    const [groupIds, setGroupIds] = useState<number[]>([]);
    // 勾著的群組在別處被刪了：拿掉並說一聲（清單讀到了才算，空清單也算——不然那一格不見了，id 卻留著，每次送出都被拒絕）。
    // A ticked group deleted elsewhere leaves, with a notice (only once the list was read; an empty list counts — else
    // its tile is gone while its id stays and every submit is refused).
    const groupOptions = useMemo(() => (keyGroupsLoaded ? keyGroups.map((g) => ({ id: g.id, name: g.name })) : null), [keyGroups, keyGroupsLoaded]);
    const { gone: goneGroups } = useShownSelection(groupIds, setGroupIds, groupOptions);
    const [moreOpen, setMoreOpen] = useState(false);
    // null = 還沒選：用站台的預設（沒有上限 = 不到期，有上限 = 用滿）。/ null = not chosen: the site's default (never without a limit, else the whole lifetime).
    const [picked, setPicked] = useState<KeyExpiryChoice | null>(null);
    const [expiryDate, setExpiryDate] = useState("");
    const [computed, setComputed] = useState<{ key: string; fp: string } | null>(null);
    const [submitting, setSubmitting] = useState(false);
    const [step, setStep] = useState<AddStep>("key");

    const parsed = useMemo(() => parsePublicKey(key), [key]);
    const problem = key.trim() ? keyProblem(key) : null;
    const name = nameInput ?? parsed?.comment ?? "";
    const fp = computed?.key === key ? computed.fp : null;

    useEffect(() => {
        if (!parsed) return;
        let cancelled = false;
        fingerprint(parsed)
            .then((v) => !cancelled && setComputed({ key, fp: v }))
            .catch(() => {});
        return () => {
            cancelled = true;
        };
    }, [parsed, key]);

    const maxDays = limits?.max_days ?? 0;
    // 站台的規則晚到、或上限變了：選的那格不在了就退回預設。/ The rule arrived late or changed: a choice no longer offered falls back to the default.
    const choice: KeyExpiryChoice = picked !== null && keyExpiryChoices(maxDays).includes(picked) ? picked : defaultKeyExpiry(maxDays);
    const expiresAt = keyExpiryValue(choice, expiryDate, maxDays);
    const keyReady = !!key.trim() && !problem && !!name.trim() && expiresAt !== undefined;

    // 裝置多時可搜尋；已勾的不會因為篩選而被取消。/ Searchable when there are many; ticks survive filtering.
    const filter = useDeviceFilter(devices, { device: (d) => d });
    const toggleDevice = (id: number) => setDeviceIds((ids) => (ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]));
    const matching = filter.filtered.map((d) => d.tunnel_id);
    const allPicked = matching.length > 0 && matching.every((id) => deviceIds.includes(id));

    // 選的群組已經授予出去：它們會把這把金鑰帶到哪些裝置、哪些帳號（聯集；第二步說清楚，按鈕照實說）。
    // The chosen groups are already given somewhere: where they bring this key, and to which accounts (the union; step 2
    // says so, the button tells the truth).
    const chosenGroups = useMemo(() => keyGroups.filter((g) => groupIds.includes(g.id)), [keyGroups, groupIds]);
    const brings = useMemo(() => groupBringsTo(chosenGroups, tunnelGroups, devices), [chosenGroups, tunnelGroups, devices]);
    // 標題只寫真的帶到裝置的群組。/ The title names only the groups that really bring it somewhere.
    const groupNames = [...new Set(brings.flatMap((b) => b.via.map((g) => g.name)))].join(", ");
    // 選的群組有授予、但範圍還算不出來（通道群組還沒讀到）：不說「先不放到裝置」。
    // The chosen groups are given somewhere but the reach is not known yet (tunnel groups not read): never "without devices".
    const groupsGiven = chosenGroups.some((g) => g.grants.length > 0);
    const broughtTo = new Map(brings.map((b) => [b.device.tunnel_id, b]));

    // `telepy keys add` 開的：只有金鑰這一步（文件說的「網頁上按一下」）——要放到哪台裝置，telepy 自己接著做。
    // Opened by `telepy keys add`: the key step only (the docs' "one click in the web") — telepy places it on a device itself afterwards.
    const twoSteps = devices.length > 0 && !initial?.fromCli;
    const tabs: StepTab<AddStep>[] = [
        {
            value: "key",
            label: t("keys.add.stepKey"),
            state: keyReady ? "done" : problem ? "attention" : "todo",
            status: keyReady ? name.trim() : problem ? t("keys.add.stepKeyProblem") : t("keys.add.stepKeyTodo"),
        },
        {
            value: "devices",
            label: t("keys.add.stepDevices"),
            state: deviceIds.length > 0 || brings.length > 0 ? "done" : "todo",
            status:
                deviceIds.length > 0
                    ? t("keys.installOnSelected", { count: deviceIds.length })
                    : brings.length > 0
                      ? t("keys.add.stepDevicesGroup", { count: brings.length })
                      : t("keys.add.stepDevicesTodo"),
        },
    ];

    const submit = async () => {
        if (!keyReady || submitting || expiresAt === undefined) return;
        setSubmitting(true);
        const ok = await onSubmit({ key, name, description, deviceIds, groupIds, expiresAt });
        setSubmitting(false);
        if (ok) onClose();
        // 沒成功：錯誤已經用通知說了；回到金鑰那一步，要改的欄位都在那裡。/ Refused: a toast said why; back to the key step, where the fields are.
        else setStep("key");
    };

    const onForm = (e: React.FormEvent) => {
        e.preventDefault();
        // 第一步按 Enter = 下一步，不是直接送出。/ Enter on the first step moves on; it does not submit.
        if (twoSteps && step === "key") {
            if (keyReady) setStep("devices");
        } else void submit();
    };

    const submitLabel = submitting ? (
        <>
            <Loader2 className="animate-spin" /> {t("keys.adding")}
        </>
    ) : deviceIds.length > 0 ? (
        // 勾的加上群組帶去的：這把實際會到幾台。/ Ticked plus the group's: how many devices the key really lands on.
        t("keys.addAndInstall", { count: new Set([...deviceIds, ...broughtTo.keys()]).size })
    ) : brings.length > 0 ? (
        // 不勾也會裝上：群組會帶過去，所以不說「先不放到裝置」。/ Installed anyway through the group, so not "without devices".
        t("keys.add.submitViaGroup", { count: brings.length })
    ) : twoSteps && !groupsGiven ? (
        t("keys.add.submitNoDevices")
    ) : (
        t("keys.addModalTitle")
    );

    const keyStep = (
        <div className="space-y-5">
            {initial?.fromCli && initial.key === key && (
                <Callout tone="warning" icon={<Terminal />} title={t("keys.fromCli.title")}>
                    {t("keys.fromCli.body")}
                </Callout>
            )}
            <div className="space-y-2">
                <Field id="add-key-content" label={t("keys.sshPublicKey")} required error={problem ? t(PROBLEM[problem]) : undefined}>
                    <Textarea
                        required
                        autoFocus
                        rows={3}
                        value={key}
                        onChange={(e) => setKey(e.target.value)}
                        spellCheck={false}
                        className="font-mono text-xs leading-relaxed md:text-xs"
                        placeholder="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA… you@laptop"
                    />
                </Field>
                {parsed && !problem ? (
                    <div className="flex flex-wrap items-center gap-2 rounded-lg bg-surface px-2.5 py-2 ring-1 ring-inset ring-border" data-testid="add-key-preview">
                        <KeyTypeBadge type={parsed.label} bits={parsed.bits} />
                        <span className="min-w-0 font-mono text-[0.75rem] text-muted-foreground [overflow-wrap:anywhere]">{fp ?? "…"}</span>
                    </div>
                ) : (
                    // 還沒貼上可用的公鑰時才說怎麼拿；貼好了這兩行就讓位給類型與指紋。
                    // How to get one, only until a usable key is pasted; then the type and fingerprint take the place.
                    <ul className="space-y-1.5 text-xs leading-relaxed text-muted-foreground">
                        <li className="flex flex-wrap items-center gap-x-2 gap-y-1">
                            <span>{t("keys.add.howPrint")}</span>
                            <CommandChip command="cat ~/.ssh/id_ed25519.pub" />
                        </li>
                        <li className="flex flex-wrap items-center gap-x-2 gap-y-1">
                            <span>{t("keys.add.howCreate")}</span>
                            <CommandChip command="ssh-keygen -t ed25519" />
                        </li>
                    </ul>
                )}
            </div>
            <Field id="add-key-name" label={t("keys.hostFriendlyName")} required>
                <Input required value={name} onChange={(e) => setNameInput(e.target.value)} maxLength={100} placeholder={t("keys.namePlaceholder")} />
            </Field>
            <KeyExpiryField
                id="add-key-expiry"
                label={t("keys.expiry.label")}
                limits={limits}
                choice={choice}
                customDate={expiryDate}
                onChoice={setPicked}
                onCustomDate={setExpiryDate}
                hint={choice === "never" ? undefined : t("keys.expiry.hint")}
            />
            {/* 很少用到的欄位收起來；填過就留著開。/ Rarely used fields stay folded; once filled they stay open. */}
            {moreOpen || description !== "" || groupIds.length > 0 ? (
                <div className="space-y-4">
                    <Field id="add-key-description" label={t("common.description")} addon={t("common.optional")}>
                        <Input value={description} onChange={(e) => setDescription(e.target.value)} placeholder={t("keys.descriptionPlaceholder")} />
                    </Field>
                    {keyGroups.length > 0 && (
                        <Field id="add-key-group" label={t("groups.key.field")} addon={t("common.optional")} hint={t("groups.key.fieldHint")}>
                            <KeyGroupsPick groups={keyGroups} picked={groupIds} onChange={setGroupIds} />
                        </Field>
                    )}
                    <SelectionGone gone={goneGroups} />
                </div>
            ) : (
                <Button type="button" variant="ghost" size="sm" className="-ml-2 text-muted-foreground" onClick={() => setMoreOpen(true)}>
                    <ChevronDown /> {keyGroups.length > 0 ? t("keys.add.moreWithGroup") : t("keys.add.more")}
                </Button>
            )}
        </div>
    );

    const devicesStep = (
        <fieldset className="min-w-0 space-y-3">
            <legend className="sr-only">{t("keys.add.stepDevices")}</legend>
            <p className="text-sm leading-relaxed text-muted-foreground">{t("keys.add.devicesIntro")}</p>
            {brings.length > 0 && (
                <Callout icon={<Layers />} title={t("keys.add.groupBrings", { name: groupNames, count: brings.length })}>
                    <span className="block">
                        {brings.map((b, i) => (
                            <React.Fragment key={b.device.tunnel_id}>
                                {i > 0 && ", "}
                                <span className="text-foreground">{b.device.host_friendly_name}</span>{" "}
                                <span className="text-muted-foreground">{b.all ? t("keys.add.groupAllAccounts") : t("keys.add.groupOnly", { accounts: b.accounts.join(", ") })}</span>
                            </React.Fragment>
                        ))}
                    </span>
                    <span className="mt-1 block">{t("keys.add.groupTickHint")}</span>
                </Callout>
            )}
            <div className="flex flex-wrap items-center gap-2">
                <div className="min-w-0 flex-1 basis-56">
                    <DeviceFilterBar filter={filter} modes={["all"]} />
                </div>
                {matching.length > 1 && (
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => setDeviceIds((ids) => (allPicked ? ids.filter((id) => !matching.includes(id)) : [...new Set([...ids, ...matching])]))}
                    >
                        {allPicked ? t("keys.add.pickNone") : t("keys.add.pickAll", { count: matching.length })}
                    </Button>
                )}
            </div>
            <PageHold pager={filter.pager} resetKey={filter.query}>
                <div className="grid gap-1.5 p-px sm:grid-cols-2">
                    {filter.visible.map((d) => (
                        <label
                            key={d.tunnel_id}
                            className="flex cursor-pointer items-start gap-2.5 rounded-lg px-2.5 py-2 ring-1 ring-border transition-colors hover:bg-muted/40 has-[:checked]:bg-primary/6 has-[:checked]:ring-primary/30"
                        >
                            <input type="checkbox" checked={deviceIds.includes(d.tunnel_id)} onChange={() => toggleDevice(d.tunnel_id)} className="mt-0.5 size-4 accent-primary" />
                            <span className="min-w-0">
                                <span className="flex flex-wrap items-center gap-x-1.5 text-sm text-foreground">
                                    <HardDrive size={13} className="shrink-0 text-muted-foreground" aria-hidden />
                                    <span className="min-w-0 [overflow-wrap:anywhere]">{d.host_friendly_name}</span>
                                    {broughtTo.has(d.tunnel_id) && (
                                        <span className="inline-flex items-center gap-1 text-[0.75rem] text-muted-foreground">
                                            <Layers size={11} className="shrink-0" aria-hidden />
                                            {t("keys.add.viaGroup", { name: (broughtTo.get(d.tunnel_id)?.via ?? []).map((g) => g.name).join(", ") })}
                                        </span>
                                    )}
                                </span>
                                <span className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[0.75rem] text-muted-foreground">
                                    <OnlineDot online={d.online} />
                                    <span className="font-mono">{d.accounts.length ? d.accounts.join(", ") : t("keys.status.noAccounts")}</span>
                                </span>
                            </span>
                        </label>
                    ))}
                </div>
            </PageHold>
            <DeviceFilterFooter filter={filter} />
        </fieldset>
    );

    const current: AddStep = twoSteps ? step : "key";
    return (
        <Modal
            isOpen
            onClose={onClose}
            title={t("keys.addModalTitle")}
            description={t("keys.addModalDescription")}
            icon={<KeyRound />}
            size={twoSteps ? "4xl" : "2xl"}
            fixedHeight={twoSteps ? "phone" : false}
            nav={twoSteps ? <StepTabs tabs={tabs} value={current} onChange={setStep} aria-label={t("keys.addModalTitle")} /> : undefined}
            footer={
                current === "devices" ? (
                    <>
                        {!keyReady && <span className="mr-auto text-sm text-warning">{t("keys.add.keyFirst")}</span>}
                        <Button type="button" variant="outline" onClick={() => setStep("key")} disabled={submitting}>
                            <ArrowLeft /> {t("ui.steps.back")}
                        </Button>
                        <Button type="submit" form="add-key-form" disabled={submitting || !keyReady} className="h-auto min-h-9 min-w-0 shrink py-1.5 whitespace-normal text-left">
                            {submitLabel}
                        </Button>
                    </>
                ) : (
                    <>
                        <Button type="button" variant="outline" onClick={onClose} disabled={submitting}>{t("common.cancel")}</Button>
                        <Button type="submit" form="add-key-form" disabled={submitting || !keyReady}>
                            {twoSteps ? (
                                <>
                                    {t("ui.steps.next", { step: t("keys.add.stepDevices") })} <ArrowRight />
                                </>
                            ) : (
                                submitLabel
                            )}
                        </Button>
                    </>
                )
            }
        >
            <form id="add-key-form" onSubmit={onForm}>
                {/* 兩步疊在同一格（沒輪到的那步看不見、碰不到），視窗的高度由比較高的那一步決定，換步時不變；`HeightHold`
                    讓它只長不縮（收起「不到期」的提醒也不會矮回去）。輸入、搜尋與頁碼在切換時都還在。手機上對話框佔滿螢幕，
                    沒輪到的那步直接不佔位置。
                    Both steps share one grid cell (the one not showing is invisible and inert), so the taller step sets the
                    dialog's height and switching steps keeps it; `HeightHold` lets it grow but never shrink (folding the
                    "never" notice away does not make it shorter). Typing, search and page survive a switch. On phones the
                    dialog fills the screen and the step not showing takes no room at all. */}
                <HeightHold>
                    <div className="grid">
                        <div role="tabpanel" aria-hidden={current !== "key"} inert={current !== "key"} className={cn(PANEL, current !== "key" && HIDDEN)}>{keyStep}</div>
                        {twoSteps && (
                            <div role="tabpanel" aria-hidden={current !== "devices"} inert={current !== "devices"} className={cn(PANEL, current !== "devices" && HIDDEN)}>{devicesStep}</div>
                        )}
                    </div>
                </HeightHold>
            </form>
        </Modal>
    );
}
