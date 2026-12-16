/**
 * 金鑰詳情，分頁放在左側欄（跟偏好設定一樣），視窗固定高度、切頁不跳動：
 * 「概覽」= ID、類型與演算法、長度（位元）、指紋的三種寫法（SHA256、SHA256 十六進位、MD5 十六進位，各自可複製——不同工具
 * 顯示的不一樣）、效期、建立 / 最後使用與它在幾台裝置上；「編輯」= 名稱、說明、群組、公鑰（不能和別把重複；
 * 換了內容，Telepy 會在每台有這把金鑰的裝置上換成新的）與效期；「裝置」= 它怎麼到每台裝置（直接加入 / 群組授予）與每個帳號上的狀態，按鈕立即生效。
 * 有沒存的改動或要修正的欄位時，「編輯」分頁標一個點；「儲存」只在編輯頁或有改動時出現。
 * Key details with tabs in a side rail (like Preferences) and a fixed height: Overview (id, type and algorithm, size
 * in bits, the fingerprint's three spellings — SHA256, SHA256 in hex, MD5 in hex, each copyable, since tools differ in
 * which they show —, expiry, created / last used, how many devices), Edit (name, description, group, public key — unique; new key
 * material is re-installed on every device that has it — and expiry) and Devices (its state on every device
 * account and how it gets there — added directly / granted by a group; its buttons apply at once). Unsaved or invalid fields dot the Edit tab; Save shows there or while dirty.
 */
import React, { useEffect, useMemo, useState } from "react";
import { ArrowRight, HardDrive, Hash, Info, KeyRound, Loader2, Pencil, Save, Settings2 } from "lucide-react";
import { Modal } from "@/components/ui/Modal";
import { NavTabLabel, NavTabs } from "@/components/ui/nav-tabs";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Field } from "@/components/ui/field";
import { Callout } from "@/components/ui/callout";
import { CopyButton } from "@/components/ui/CopyButton";
import { Chip, Property, PropertyList, Section } from "@/components/ui/section";
import { useI18n } from "@/lib/i18n";
import { formatRelativeTime } from "@/lib/relativeTime";
import { fingerprint, fingerprintForms, keyProblem, parsePublicKey, shortFingerprint, type FingerprintForms, type KeyProblem } from "@/lib/sshKeys";
import type { TranslationKey } from "@/locales/en";
import type { KeyDevice, KeyTarget, UserKey } from "@/types/keys";
import type { KeyGroup } from "@/types/groups";
import type { KeyPatch, KeyPatchErrors } from "@/hooks/useKeysPage";
import { KeyTypeBadge } from "./KeyList";
import { OnlineDot, RoleBadge } from "./DeviceMatrix";
import { DirectAction, PlacementState, SourceLine, WidenPopover, useDirectAdd } from "./KeySource";
import { sourceOnDevice, type KeySource } from "@/lib/keySource";
import { DeviceFilterBar, DeviceFilterFooter, needsAttention, useDeviceFilter } from "./DeviceFilter";
import { KeyExpiryField } from "@/components/keys/KeyExpiryField";
import { KeyExpiryText } from "@/components/keys/KeyList";
import { expiryState, keyExpiryValue, localDate, type KeyExpiryChoice, type KeyLimits } from "@/lib/keyExpiry";
import { useDraftFields, useSetDraft } from "@/hooks/useDraft";
import { useShownSelection } from "@/hooks/useShownSelection";
import { SelectionGone } from "@/components/ui/selection-gone";
import { PageHold } from "@/components/ui/page-hold";
import { KeyGroupsPick } from "@/components/keys/KeyGroupsPick";
import { sameIds } from "@/lib/groups";

const PROBLEM: Record<KeyProblem, TranslationKey> = {
    invalid: "keys.problem.invalid",
    multiline: "keys.problem.multiline",
    dsa: "keys.problem.dsa",
    rsaShort: "keys.problem.rsaShort",
};

interface DevicesProps {
    /** 我能用的每台裝置（含這把金鑰不在清單上的）。/ Every device I can use. */
    devices: KeyDevice[];
    /** 正在切換的 `${tunnelId}:${keyId}`。/ Cells being toggled. */
    pending: Set<string>;
    onToggle: (device: KeyDevice, key: UserKey, on: boolean) => void;
    onManageDevice: (device: KeyDevice) => void;
    /**
     * 裝置那邊的變更還在跑、或矩陣還沒讀到變更後的資料：直接加入先等（來源可能已經不一樣）。
     * A change on the device side is running, or the matrix has not read past it: direct adds wait (the source may differ).
     */
    sourceLocked?: boolean;
    /** 我的金鑰群組（選這把金鑰在哪一組）。/ My key groups (to pick this key's group). */
    keyGroups?: KeyGroup[];
    /** 金鑰群組讀到了沒（讀到之前不把「清單裡沒有」當成「被刪了」）。/ Whether the key groups were read (before that,
     *  "not in the list" is not taken for "deleted"). */
    keyGroupsLoaded?: boolean;
    /** 站台對金鑰效期的規則（null = 還沒讀到）。/ The site's rule for key lifetimes (null = not read yet). */
    limits?: KeyLimits | null;
}

export function KeyDetailsModal({
    keyItem,
    onClose,
    onSave,
    ...devices
}: {
    keyItem: UserKey | null;
    /** 打開時先到哪一頁（例如清單上的「放到裝置」直接開「裝置」）。/ The tab to open on (the list's "Put on devices" opens Devices). */
    initialTab?: KeyDetailsTab;
    /** 換頁時（檢視視窗把它寫回網址，退回來時還在同一頁）。/ On a tab change (the inspector writes it back to the URL). */
    onTabChange?: (tab: KeyDetailsTab) => void;
    onClose: () => void;
    /** 回傳欄位錯誤;null = 成功。/ Returns field errors; null on success. */
    onSave: (key: UserKey, patch: KeyPatch) => Promise<KeyPatchErrors | null>;
} & DevicesProps) {
    // 每把金鑰一份新表單(key = 金鑰 id):換一把就重設。/ Fresh form per key (keyed by id).
    return keyItem ? <KeyDetailsBody key={keyItem.id} keyItem={keyItem} onClose={onClose} onSave={onSave} {...devices} /> : <Modal isOpen={false} onClose={onClose} title="" />;
}

/**
 * 這把金鑰在每台裝置上：在那裡（直接加入或金鑰群組授予）的才有 targets；`source` = 怎麼到這台、各涵蓋哪些帳號。
 * The key on every device: targets when it is there (added directly or granted by key groups); `source` = how it
 * gets there and which accounts each way covers.
 */
type Placement = { device: KeyDevice; targets: KeyTarget[] | null; source: KeySource };

/** 這把金鑰在幾台上、幾台全裝好、幾台要處理。/ Devices with this key, fully installed, needing attention. */
function deviceCounts(devices: KeyDevice[], keyId: number) {
    let on = 0;
    let installed = 0;
    let problems = 0;
    for (const device of devices) {
        const targets = device.keys.find((x) => x.user_key_id === keyId)?.targets;
        if (!targets) continue;
        on++;
        if (targets.length > 0 && targets.every((x) => x.status === "installed")) installed++;
        if (needsAttention(targets, device.online)) problems++;
    }
    return { on, installed, problems, total: devices.length };
}

export type KeyDetailsTab = "overview" | "edit" | "devices";

function rank(p: Placement): number {
    if (p.targets && needsAttention(p.targets, p.device.online)) return 0;
    return p.targets ? 1 : 2;
}

/**
 * 很多台也看得完：摘要、問題排前面、搜尋 / 篩選。每台一列：怎麼到這台（直接加入 / 群組授予，各自的帳號）與一顆
 * 依來源改字的按鈕；群組只給部分帳號時，直接加入要先確認。
 * Scales to many devices: a summary, problems first, search / filter. One row per device: how the key gets there
 * (added directly / granted by a group, with their accounts) and one button whose words follow that; when the group
 * grants only some accounts, adding directly asks first.
 */
function KeyDevices({ keyItem, devices, pending, onToggle, onManageDevice, sourceLocked = false }: { keyItem: UserKey } & Omit<DevicesProps, "limits" | "keyGroups">) {
    const { t } = useI18n();
    const placements = useMemo<Placement[]>(
        () =>
            devices
                .map((device) => ({ device, targets: device.keys.find((x) => x.user_key_id === keyItem.id)?.targets ?? null, source: sourceOnDevice(device, keyItem.id) }))
                .sort((a, b) => rank(a) - rank(b) || a.device.host_friendly_name.localeCompare(b.device.host_friendly_name)),
        [devices, keyItem.id]
    );
    const onList = placements.filter((p) => p.targets);
    const { installed, problems } = deviceCounts(devices, keyItem.id);
    const filter = useDeviceFilter(placements, {
        device: (p) => p.device,
        isOn: (p) => !!p.targets,
        isProblem: (p) => !!p.targets && needsAttention(p.targets, p.device.online),
        initial: onList.length > 0 ? "on" : "all",
    });

    if (devices.length === 0) {
        return <p className="rounded-xl border border-dashed border-border px-4 py-4 text-center text-sm leading-relaxed text-muted-foreground">{t("keys.matrix.emptyBody")}</p>;
    }
    return (
        <div className="space-y-3">
            <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted-foreground">
                <span>{t("keys.details.devicesSummary", { on: onList.length, total: devices.length })}</span>
                {installed > 0 && <Chip tone="success">{t("keys.details.installedCount", { count: installed })}</Chip>}
                {problems > 0 && <Chip tone="warning">{t("keys.details.problemCount", { count: problems })}</Chip>}
            </p>
            <DeviceFilterBar filter={filter} />
            {/* 翻頁時保留整頁高度：最後一頁筆數少，頁碼列也不會往上跳。/ Keeps a whole page's height while paging, so the pager never jumps up. */}
            <PageHold pager={filter.pager} resetKey={`${filter.query}|${filter.mode}`}>
            <ul className="divide-y divide-border/70 rounded-xl ring-1 ring-inset ring-border/80">
                {filter.visible.map(({ device, targets, source }) => (
                    <DeviceRow
                        key={device.tunnel_id}
                        device={device}
                        targets={targets}
                        source={source}
                        keyItem={keyItem}
                        busy={pending.has(`${device.tunnel_id}:${keyItem.id}`)}
                        locked={sourceLocked}
                        onToggle={onToggle}
                        onManageDevice={onManageDevice}
                    />
                ))}
            </ul>
            </PageHold>
            <DeviceFilterFooter filter={filter} />
        </div>
    );
}

/**
 * 裝置清單的一列：名稱、來源、各帳號狀態，以及依來源改字的按鈕。確認是按鈕旁的浮層，換頁就跟著這一列卸載。
 * One row of the device list: name, source, per-account state and the button whose words follow the source. The
 * confirmation is a popover by the button and goes away with the row when the page changes.
 */
function DeviceRow({
    device,
    targets,
    source,
    keyItem,
    busy,
    onToggle,
    onManageDevice,
    locked,
}: Placement & { keyItem: UserKey; busy: boolean; locked: boolean } & Pick<DevicesProps, "onToggle" | "onManageDevice">) {
    const { t } = useI18n();
    const { open: asking, shown, mark, returnRef, request, cancel, confirm } = useDirectAdd(source, () => onToggle(device, keyItem, true), busy || locked);
    return (
        <li className="flex flex-wrap items-start justify-between gap-x-3 gap-y-1.5 px-3.5 py-2.5">
            <div className="flex min-w-0 flex-[1_1_14rem] flex-col gap-1">
                <span className="flex flex-wrap items-center gap-2 text-sm">
                    <span className="truncate text-foreground">{device.host_friendly_name}</span>
                    <RoleBadge role={device.role} />
                    <OnlineDot online={device.online} />
                </span>
                <SourceLine source={source} />
                {targets && <PlacementState targets={targets} online={device.online} expired={keyItem.expired} allowedCount={device.account_list.length} />}
            </div>
            <div className="ml-auto flex shrink-0 items-center gap-1">
                <WidenPopover open={asking} shown={shown} mark={mark} busy={busy || locked} deviceName={device.host_friendly_name} onCancel={cancel} onConfirm={confirm}>
                    <span className="inline-flex">
                        <DirectAction
                            ref={returnRef}
                            source={source}
                            busy={busy}
                            disabled={locked}
                            keyName={keyItem.host_friendly_name}
                            deviceName={device.host_friendly_name}
                            onAdd={request}
                            onRemove={() => onToggle(device, keyItem, false)}
                        />
                    </span>
                </WidenPopover>
                <Button type="button" variant="ghost" size="xs" onClick={() => onManageDevice(device)} className="text-muted-foreground hover:text-foreground" title={t("keys.matrix.manage")}>
                    <Settings2 /> <span className="sr-only sm:not-sr-only">{t("keys.matrix.manage")}</span>
                </Button>
            </div>
        </li>
    );
}

/** 指紋的一種寫法：小標 + 整串（可換行）+ 複製。/ One spelling of the fingerprint: a small label, the whole value (wrapping) and copy. */
function FingerprintRow({ label, value }: { label: string; value: string }) {
    return (
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-1 @md:grid-cols-[6.5rem_minmax(0,1fr)_auto] @md:gap-x-3">
            <span className="col-span-2 text-xs text-muted-foreground @md:col-span-1">{label}</span>
            <span className="min-w-0 break-all font-mono text-xs text-foreground">{value}</span>
            <CopyButton value={value} className="size-7" />
        </div>
    );
}

function KeyDetailsBody({
    keyItem,
    initialTab = "overview",
    onTabChange,
    onClose,
    onSave,
    keyGroups = [],
    keyGroupsLoaded = true,
    limits = null,
    ...devices
}: {
    keyItem: UserKey;
    initialTab?: KeyDetailsTab;
    onTabChange?: (tab: KeyDetailsTab) => void;
    onClose: () => void;
    onSave: (key: UserKey, patch: KeyPatch) => Promise<KeyPatchErrors | null>;
} & DevicesProps) {
    const { t, tn, locale } = useI18n();
    // 這把現在在哪些群組（照群組清單的順序）。/ The groups this key is in now (in the group list's order).
    const currentGroups = useMemo(() => keyGroups.filter((g) => g.key_ids.includes(keyItem.id)).map((g) => g.id), [keyGroups, keyItem.id]);
    // 表單只記改過的欄位，沒動過的跟著最新存好的值（另一筆儲存剛回來時，不會把舊公鑰當成新改的送出去）。
    // The form keeps only changed fields; untouched ones follow the latest saved value (a save landing meanwhile never
    // makes the old key look like a new change).
    const savedFields = useMemo(
        () => ({ host_friendly_name: keyItem.host_friendly_name, key: keyItem.key, description: keyItem.description ?? "" }),
        [keyItem.host_friendly_name, keyItem.key, keyItem.description]
    );
    const { value: form, set: setFormField } = useDraftFields(savedFields);
    // 沒改過就跟著金鑰現在所在的群組（群組清單晚到也一樣），不會把「還沒載入」當成「移出群組」送出去。
    // Follows the key's current group until changed here (also when the groups arrive late), so "not loaded yet" is
    // never sent as "no group".
    // 別處把這把金鑰移出 / 放進某個群組時，人在這裡勾的重放在新的那一組上（`useSetDraft`），不會整組蓋回去。
    // When the key is taken out of or put into a group elsewhere, what was ticked here is replayed on the new set
    // (`useSetDraft`) instead of writing the whole old set back.
    const { value: groupIds, set: setGroupIds } = useSetDraft(currentGroups);
    // 勾著的群組在別處被刪了：拿掉並說一聲（清單讀到了才算，空清單也算）。/ A ticked group deleted elsewhere leaves, with
    // a notice (only once the list was read; an empty list counts).
    const groupOptions = useMemo(() => (keyGroupsLoaded ? keyGroups.map((g) => ({ id: g.id, name: g.name })) : null), [keyGroups, keyGroupsLoaded]);
    const { gone: goneGroups } = useShownSelection(groupIds, setGroupIds, groupOptions);
    // 效期：null = 沒動。/ Expiry: null = untouched.
    const [expiryChoice, setExpiryChoice] = useState<KeyExpiryChoice | null>(null);
    const [expiryDate, setExpiryDate] = useState("");
    const maxDays = limits?.max_days ?? 0;
    const [serverErrors, setServerErrors] = useState<KeyPatchErrors>({});
    const [saving, setSaving] = useState(false);
    const [tab, setTabState] = useState<KeyDetailsTab>(initialTab);
    // 網址的分頁變了（上一頁 / 下一頁落在同一把金鑰的另一頁）：跟著它。/ The URL's tab changed (Back / Forward on this key): follow it.
    const [seenTab, setSeenTab] = useState(initialTab);
    if (initialTab !== seenTab) {
        setSeenTab(initialTab);
        setTabState(initialTab);
    }
    // 這份表單還在不在（儲存回來時視窗可能已經關了或換成別的）。/ Whether this form is still mounted (a save may return after it closed).
    const alive = React.useRef(true);
    useEffect(() => {
        alive.current = true;
        return () => {
            alive.current = false;
        };
    }, []);
    const formRef = React.useRef<HTMLFormElement>(null);
    // 各頁共用同一個捲動區，切頁時回到頂端。/ The pages share one scroll area; start at the top.
    const setTab = (next: KeyDetailsTab) => {
        setTabState(next);
        onTabChange?.(next);
        const scroller = formRef.current?.parentElement;
        if (scroller) scroller.scrollTop = 0;
    };

    // 刪掉而不是設成 undefined:合併 {...live, ...server} 時 undefined 會蓋掉即時檢查的錯誤。
    // Delete rather than set undefined, which would shadow the live error when merging.
    const dropError = (name: keyof KeyPatchErrors) =>
        setServerErrors((e) => {
            if (!(name in e)) return e;
            const next = { ...e };
            delete next[name];
            return next;
        });
    const setField = (name: keyof typeof form, value: string) => {
        setFormField(name, value);
        dropError(name);
    };

    const patch = useMemo(() => {
        const p: KeyPatch = {};
        if (form.host_friendly_name.trim() !== keyItem.host_friendly_name) p.host_friendly_name = form.host_friendly_name.trim();
        if (form.key.trim() !== keyItem.key.trim()) p.key = form.key.trim();
        if (form.description !== (keyItem.description ?? "")) p.description = form.description;
        if (!sameIds(groupIds, currentGroups)) p.group_ids = groupIds;
        if (expiryChoice !== null) {
            const v = keyExpiryValue(expiryChoice, expiryDate, maxDays);
            if (v !== undefined) p.expires_at = v;
        }
        return p;
    }, [form, keyItem, expiryChoice, expiryDate, maxDays, groupIds, currentGroups]);
    const dirty = Object.keys(patch).length > 0;
    const keyChanged = patch.key !== undefined;

    const liveErrors: KeyPatchErrors = {};
    if (!form.host_friendly_name.trim()) liveErrors.host_friendly_name = t("keys.nameRequired");
    if (keyChanged) {
        const problem = form.key.trim() ? keyProblem(form.key) : "invalid";
        if (problem) liveErrors.key = t(PROBLEM[problem]);
    }
    // 選了「自選日期」卻還沒有能用的日期：不能存（不然其他欄位存了，效期卻沒動）。
    // "A date" picked without a usable one: no saving (else the other fields save and the expiry silently stays).
    if (expiryChoice === "custom" && keyExpiryValue("custom", expiryDate, maxDays) === undefined) {
        liveErrors.expires_at = maxDays > 0 ? t("keys.expiry.dateInvalidLimit", { days: maxDays }) : t("keys.expiry.dateInvalid");
    }
    const errors = { ...liveErrors, ...serverErrors };
    const valid = Object.keys(liveErrors).length === 0;

    // 編輯中的公鑰即時預覽(與新增視窗相同)。/ Live preview of the edited key, as in the add dialog.
    const parsed = useMemo(() => parsePublicKey(form.key), [form.key]);
    const [computed, setComputed] = useState<{ key: string; fp: string } | null>(null);
    useEffect(() => {
        if (!parsed) return;
        let cancelled = false;
        fingerprint(parsed).then((v) => !cancelled && setComputed({ key: form.key, fp: v })).catch(() => {});
        return () => {
            cancelled = true;
        };
    }, [parsed, form.key]);
    const previewFp = computed?.key === form.key ? computed.fp : null;

    // 存著的那把公鑰的三種指紋寫法與演算法名稱（瀏覽器裡算；舊資料解析不了就只有後端給的 SHA256）。
    // The saved key's three fingerprint spellings and its algorithm name (computed here; a legacy key that does not
    // parse keeps only the backend's SHA256).
    const saved = useMemo(() => parsePublicKey(keyItem.key), [keyItem.key]);
    const [forms, setForms] = useState<{ key: string; forms: FingerprintForms } | null>(null);
    useEffect(() => {
        if (!saved) return;
        let cancelled = false;
        fingerprintForms(saved).then((v) => !cancelled && setForms({ key: keyItem.key, forms: v })).catch(() => {});
        return () => {
            cancelled = true;
        };
    }, [saved, keyItem.key]);
    const prints = forms?.key === keyItem.key ? forms.forms : null;

    const fmt = (iso: string) => new Date(iso).toLocaleString(locale);
    const counts = deviceCounts(devices.devices, keyItem.id);
    const hasErrors = Object.keys(errors).length > 0;
    const tabs = [
        { value: "overview" as const, label: t("keys.details.tabOverview"), hint: t("keys.details.tabOverviewHint"), icon: <Info /> },
        { value: "edit" as const, label: <NavTabLabel label={t("keys.details.tabEdit")} mark={hasErrors ? "error" : dirty ? "dirty" : null} />, hint: t("keys.details.tabEditHint"), icon: <Pencil /> },
        {
            value: "devices" as const,
            label: <NavTabLabel label={t("keys.details.tabDevices")} mark={counts.problems > 0 ? "error" : null} />,
            hint: t("keys.details.tabDevicesHint", { on: counts.on, total: counts.total }),
            icon: <HardDrive />,
        },
    ];
    const showSave = tab === "edit" || dirty;

    const submit = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!dirty || !valid || saving) return;
        setSaving(true);
        const errs = await onSave(keyItem, patch);
        // 已經關掉或換成別的了：不再關一次、也不切頁（不然瀏覽紀錄會多退一步）。/ Gone already: neither close again nor switch tabs.
        if (!alive.current) return;
        setSaving(false);
        if (errs) {
            setServerErrors(errs);
            setTab("edit");
        } else onClose();
    };

    return (
        <Modal
            isOpen
            onClose={onClose}
            // 身分卡：上方小字說這是一把 SSH 金鑰，大標題是它的名稱（跟裝置視窗同一個樣子；手機上側欄沒有名稱）。
            // An identity card: a small line says this is an SSH key, the title is its name (as on a device; phones
            // show no name in the rail).
            eyebrow={t("keys.key.kind")}
            title={keyItem.host_friendly_name}
            description={
                <span className="flex flex-wrap items-center gap-1.5">
                    <Chip mono title={t("keys.keyId")}><Hash /> {keyItem.id}</Chip>
                    <KeyTypeBadge type={keyItem.key_type} bits={keyItem.bits} />
                </span>
            }
            icon={<KeyRound />}
            size="5xl"
            fixedHeight
            nav={
                <div className="space-y-4">
                    {/* 這把金鑰的指紋（桌面在側欄上方；名稱已經是標題）。/ The key's fingerprint, top of the rail on desktop (the name is the title). */}
                    {keyItem.fingerprint && (
                        <div className="hidden min-w-0 px-1.5 sm:block">
                            <span className="block truncate font-mono text-xs text-muted-foreground" title={keyItem.fingerprint}>{shortFingerprint(keyItem.fingerprint)}</span>
                        </div>
                    )}
                    <NavTabs tabs={tabs} value={tab} onChange={setTab} aria-label={t("keys.detailsTitle")} />
                </div>
            }
            footer={
                <>
                    {dirty && tab !== "edit" && <span className="mr-auto text-sm text-muted-foreground">{t("ui.tabUnsaved")}</span>}
                    <Button variant="outline" onClick={onClose} disabled={saving}>{t("common.close")}</Button>
                    {showSave && (
                        <Button type="submit" form="key-details-form" disabled={saving || !dirty || !valid}>
                            {saving ? <Loader2 className="animate-spin" /> : <Save />} {t("common.saveChanges")}
                        </Button>
                    )}
                </>
            }
        >
            <form ref={formRef} id="key-details-form" onSubmit={submit}>
                <div role="tabpanel" hidden={tab !== "overview"}>
                    <PropertyList>
                        <Property label={t("keys.keyId")} mono>#{keyItem.id}</Property>
                        {keyItem.key_type && (
                            <Property label={t("keys.type")}>
                                <span className="flex flex-wrap items-baseline gap-x-2">
                                    <span>{keyItem.key_type}</span>
                                    {saved && <span className="font-mono text-xs text-muted-foreground">{saved.algorithm}</span>}
                                </span>
                            </Property>
                        )}
                        {keyItem.bits !== null && <Property label={t("keys.size")}>{t("keys.sizeBits", { bits: keyItem.bits })}</Property>}
                        <Property label={t("keys.fingerprint")}>
                            {keyItem.fingerprint ? (
                                <div className="@container space-y-1.5" data-testid="key-fingerprints">
                                    <FingerprintRow label="SHA256" value={keyItem.fingerprint} />
                                    {prints && <FingerprintRow label={t("keys.fingerprintHex", { hash: "SHA256" })} value={prints.sha256Hex} />}
                                    {prints && <FingerprintRow label={t("keys.fingerprintHex", { hash: "MD5" })} value={prints.md5} />}
                                    <p className="pt-0.5 text-xs leading-relaxed text-muted-foreground">
                                        {tn("keys.fingerprintHint", { sha: <code className="font-mono">ssh-keygen -lf</code>, md5: <code className="font-mono">ssh-keygen -E md5 -lf</code> })}
                                    </p>
                                </div>
                            ) : (
                                <span className="text-muted-foreground">{t("keys.noFingerprint")}</span>
                            )}
                        </Property>
                        {keyItem.comment && (
                            <Property label={t("keys.comment")} mono><span className="text-xs">{keyItem.comment}</span></Property>
                        )}
                        <Property label={t("keys.expiry.label")}>
                            <KeyExpiryText expiresAt={keyItem.expires_at} />
                        </Property>
                        {!!keyItem.device_of?.length && (
                            <Property label={t("keys.deviceOf.label")}>
                                <span className="block">{keyItem.device_of.map((d) => d.name).join(", ")}</span>
                                <span className="mt-0.5 block text-xs text-muted-foreground">{t("keys.deviceOf.hint")}</span>
                            </Property>
                        )}
                        <Property label={t("keys.created")}>{fmt(keyItem.created_at)}</Property>
                        <Property label={t("keys.lastUsed")}>
                            {keyItem.last_used_at ? (
                                <span title={fmt(keyItem.last_used_at)}>
                                    {formatRelativeTime(keyItem.last_used_at, locale)}
                                    {keyItem.last_used_ip && <span className="text-muted-foreground"> · {keyItem.last_used_ip}</span>}
                                </span>
                            ) : (
                                <span className="text-muted-foreground">{t("keys.neverUsed")}</span>
                            )}
                        </Property>
                        {/* 在幾台裝置上：清單裡的一列（以前是下面自己的一段，多一個標題、也把這一頁撐高）。
                            How many devices: a row of the list (it used to be a section of its own below: one more heading and a taller page). */}
                        <Property label={t("keys.onDevices")}>
                            <span className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                                <span>{t("keys.details.devicesSummary", { on: counts.on, total: counts.total })}</span>
                                {counts.installed > 0 && <Chip tone="success">{t("keys.details.installedCount", { count: counts.installed })}</Chip>}
                                {counts.problems > 0 && <Chip tone="warning">{t("keys.details.problemCount", { count: counts.problems })}</Chip>}
                                <Button type="button" variant="outline" size="xs" className="ml-auto" onClick={() => setTab("devices")}>
                                    {t("keys.details.seeDevices")} <ArrowRight />
                                </Button>
                            </span>
                        </Property>
                    </PropertyList>
                </div>

                {/* 可編輯的部分 / The editable part */}
                <div role="tabpanel" hidden={tab !== "edit"}>
                    <Section icon={<Pencil />} title={t("keys.editSection")} description={t("keys.editSectionHint")}>
                        <div className="grid gap-4 sm:grid-cols-2">
                            <Field id="key-details-name" label={t("keys.hostFriendlyName")} required error={errors.host_friendly_name}>
                                <Input value={form.host_friendly_name} onChange={(e) => setField("host_friendly_name", e.target.value)} maxLength={100} placeholder={t("keys.namePlaceholder")} />
                            </Field>
                            <Field id="key-details-description" label={t("common.description")} addon={t("common.optional")} error={errors.description}>
                                <Input value={form.description} onChange={(e) => setField("description", e.target.value)} placeholder={t("keys.descriptionPlaceholder")} />
                            </Field>
                        </div>
                        {keyGroups.length > 0 && (
                            <Field id="key-details-group" label={t("groups.key.field")} hint={t("groups.key.fieldHint")}>
                                <KeyGroupsPick groups={keyGroups} picked={groupIds} onChange={setGroupIds} />
                            </Field>
                        )}
                        <SelectionGone gone={goneGroups} />
                        <Field
                            id="key-details-key"
                            label={t("keys.publicKey")}
                            required
                            addon={form.key.trim() ? <CopyButton value={form.key.trim()} /> : undefined}
                            error={errors.key}
                            hint={!errors.key && !keyChanged ? t("keys.keyEditHint") : undefined}
                        >
                            <Textarea
                                value={form.key}
                                onChange={(e) => setField("key", e.target.value)}
                                rows={3}
                                spellCheck={false}
                                className="break-all font-mono text-xs leading-relaxed md:text-xs"
                                placeholder="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA… you@laptop"
                            />
                        </Field>
                        {parsed && keyChanged && !errors.key && (
                            <div className="flex flex-wrap items-center gap-2 rounded-lg bg-surface px-2.5 py-1.5 ring-1 ring-inset ring-border/80">
                                <KeyTypeBadge type={parsed.label} bits={parsed.bits} />
                                <span className="min-w-0 truncate font-mono text-xs text-muted-foreground">{previewFp ?? "…"}</span>
                            </div>
                        )}
                        {keyChanged && !errors.key && <Callout tone="warning">{t("keys.keyChangedHint")}</Callout>}
                        <KeyExpiryField
                            id="key-details-expiry"
                            label={t("keys.expiry.change")}
                            limits={limits}
                            choice={expiryChoice ?? (keyItem.expires_at ? "custom" : "never")}
                            customDate={expiryChoice === null && keyItem.expires_at ? localDate(new Date(keyItem.expires_at)) : expiryDate}
                            onChoice={(c) => {
                                setExpiryChoice(c);
                                dropError("expires_at");
                                if (c === "custom" && !expiryDate && keyItem.expires_at) setExpiryDate(localDate(new Date(keyItem.expires_at)));
                            }}
                            onCustomDate={(d) => {
                                setExpiryChoice("custom");
                                setExpiryDate(d);
                                dropError("expires_at");
                            }}
                            // 本來就不到期的金鑰不在這裡一直提醒；改成不到期時才說風險。/ A key that already never expires is not nagged here; the risk is said when "never" is picked.
                            untouched={expiryChoice === null}
                            warnNever={expiryChoice === "never" && keyItem.expires_at !== null}
                            error={expiryChoice === "custom" && !expiryDate ? undefined : errors.expires_at}
                            // 上限設定之前就不到期的金鑰：沒有一格亮著，說一聲它現在的狀況。/ A key without expiry from before the limit: no choice is lit, so say where it stands.
                            hint={t(
                                expiryChoice === null && keyItem.expires_at === null && maxDays > 0
                                    ? "keys.expiry.keptNever"
                                    : expiryState(keyItem.expires_at) === "expired"
                                      ? "keys.expiry.changeHintExpired"
                                      : "keys.expiry.changeHint"
                            )}
                        />
                    </Section>
                </div>

                {/* 在哪些裝置上（按鈕立即生效，與儲存無關）/ Devices (the buttons apply right away, separate from Save) */}
                <div role="tabpanel" hidden={tab !== "devices"}>
                    <Section icon={<HardDrive />} title={t("keys.onDevices")} description={t("keys.details.devicesHint")}>
                        <KeyDevices keyItem={keyItem} {...devices} />
                    </Section>
                </div>
            </form>
        </Modal>
    );
}
