/**
 * 等伺服器做完一件久一點的事（`lib/longFetch.ts`）時，畫面上說什麼：從什麼時候開始等、它說正在做什麼、連線斷了沒有。
 * 伺服器說的是步驟的代號（`{step, …}`，後端 `api::detached::Told`），這裡把它換成句子；沒有句子的步驟（才剛開始的 `begun`、伺服器比頁面新）
 * 就用那件事最一般的那句。顯示的是 `components/flow/ServerWait.tsx`，狀態在 `hooks/useWaits.ts`。
 *
 * What the page says while the server does something that takes a while (`lib/longFetch.ts`): since when, what it says it
 * is doing, whether the connection was cut. The server says the step by name (`{step, …}`, the backend's
 * `api::detached::Told`), and this turns it into a sentence; a step without one (`begun`, when it has only just started; a
 * server newer than the page) gets the plainest one for that work. Shown by `components/flow/ServerWait.tsx`, kept by `hooks/useWaits.ts`.
 */
import type { TranslationKey } from "@/locales/en";
import type { ToldStep } from "./longRequest.ts";

export interface Wait {
    /** 第幾次：同一個東西再開始一次就是新的一次。/ Which one: starting the same thing again makes a new one. */
    run: number;
    since: number;
    /** 伺服器最近說的；還沒說就沒有。/ What the server said last; nothing yet at first. */
    step: ToldStep | null;
    /** 前面的代理切斷了請求，伺服器照做。/ A proxy in front cut the request; the server goes on. */
    cut: boolean;
}

/** 還在等的，每個東西（一條通道、一台裝置）最多一個。/ What is being waited for, at most one for each thing (a tunnel, a device). */
export type Waits<K> = ReadonlyMap<K, Wait>;

/** 第 `run` 次的變化，`null` = 等完了。那一次已經結束或被新的取代時，它晚到的消息什麼都不改。/ A change to number `run`, `null` when it is over. Once it has
 *  ended or another took its place, news of it that comes late changes nothing. */
export function changed<K>(waits: Waits<K>, key: K, run: number, to: Partial<Pick<Wait, "step" | "cut">> | null): Waits<K> {
    const wait = waits.get(key);
    if (wait?.run !== run) return waits;
    const next = new Map(waits);
    if (to) next.set(key, { ...wait, ...to });
    else next.delete(key);
    return next;
}

/** 在等什麼。/ What is being waited for. */
export type WaitFor = "survey" | "keySync" | "facts" | FileWork | AuditWork;

/** 檔案管理裡做得久的。/ What takes long in the file manager. */
export type FileWork = "fileCount" | "fileDelete" | "fileCopy" | "fileMove" | "fileChmod";

/** 稽核紀錄裡做得久的：每一列都要走過一遍。/ What takes long with the audit log: every row is gone through. */
export type AuditWork = "auditVerify" | "auditPlan" | "auditReseal";

/** 檔案管理裡的一件工作：做什麼、選了幾個。/ One piece of work in the file manager: what, and how many were picked. */
export interface FileJob {
    what: FileWork;
    count: number;
}

/** 那一種裡最後開始的那件（Map 記得先後）。/ The one of that kind that was started last (a Map keeps the order). */
export function latest(working: Waits<FileJob>, what: FileWork): Wait | null {
    return [...working].filter(([job]) => job.what === what).at(-1)?.[1] ?? null;
}

/** 一步的句子：`plain` 不提名字，`named` 有帳號或正在做的那個檔，`part` 再加上正在看哪一部分。/ A step's sentence: `plain` names nothing, `named` has the accounts or the file at hand, `part` also says which part is being looked at. */
interface Sentences {
    plain?: TranslationKey;
    named?: TranslationKey;
    part?: TranslationKey;
}

interface Words {
    start: TranslationKey;
    hint: TranslationKey;
    /** 第幾個，共幾個。/ Which one of how many. */
    count?: TranslationKey;
    /** 不知道共幾個時，到現在幾個。/ How many so far, when it isn't known of how many. */
    soFar?: TranslationKey;
    /** 畫成一條：`n` 是做好了幾個（`done`）還是輪到第幾個（`at`）；沒有就不畫。/ Drawn as a bar: whether `n` says how many are done (`done`) or which one is at hand (`at`). Without it there is none. */
    bar?: "done" | "at";
    steps: Record<string, Sentences>;
}

const AUDIT: Words = { start: "waits.audit.verify", hint: "waits.audit.hint", count: "waits.audit.of", bar: "done", steps: { verify: { plain: "waits.audit.verify" } } };

export const WAITS: Record<WaitFor, Words> = {
    survey: {
        start: "waits.survey",
        hint: "waits.survey.hint",
        count: "waits.survey.count",
        steps: { login: { named: "waits.login" }, look: { named: "waits.survey.look", part: "waits.survey.part" } },
    },
    keySync: {
        start: "waits.keys",
        hint: "waits.keys.hint",
        count: "waits.keys.count",
        steps: {
            login: { named: "waits.login" },
            turn: { plain: "waits.keys.turn" },
            system: { plain: "waits.keys.system" },
            write: { plain: "waits.keys.write", named: "waits.keys.writeFor" },
            read: { plain: "waits.keys.read" },
        },
    },
    facts: {
        start: "waits.facts",
        hint: "waits.facts.hint",
        steps: { login: { named: "waits.login" }, ask: { plain: "waits.facts.ask" }, public_ip: { plain: "waits.facts.publicIp" } },
    },
    fileCount: { start: "waits.files.count", hint: "waits.files.count.hint", soFar: "waits.files.soFar", steps: { count: { plain: "waits.files.count" } } },
    fileDelete: { start: "waits.files.delete", hint: "waits.files.delete.hint", count: "waits.files.of", soFar: "waits.files.soFar", bar: "done", steps: { delete: { plain: "waits.files.delete" } } },
    fileCopy: {
        start: "waits.files.copy",
        hint: "waits.files.copy.hint",
        count: "waits.files.of",
        soFar: "waits.files.soFar",
        bar: "at",
        steps: { count: { plain: "waits.files.count" }, copy: { plain: "waits.files.copy", named: "waits.files.copyOne" } },
    },
    fileMove: { start: "waits.files.move", hint: "waits.files.move.hint", count: "waits.files.of", bar: "at", steps: { move: { plain: "waits.files.move" } } },
    fileChmod: { start: "waits.files.chmod", hint: "waits.files.chmod.hint", soFar: "waits.files.soFar", steps: { chmod: { plain: "waits.files.chmod" } } },
    auditVerify: AUDIT,
    auditPlan: { ...AUDIT, steps: { ...AUDIT.steps, plan: { plain: "waits.audit.plan" } } },
    auditReseal: { ...AUDIT, hint: "waits.audit.reseal.hint", steps: { ...AUDIT.steps, seal: { plain: "waits.audit.reseal" }, again: { plain: "waits.audit.again" } } },
};

/** 盤點的腳本自己說的每一部分（`remove_tunnel.sh` 的 `step`、`remove_tunnel.ps1` 的 `Out-Step`）。/ Every part the survey's scripts name (`step` in `remove_tunnel.sh`, `Out-Step` in `remove_tunnel.ps1`). */
export const PARTS: Record<string, TranslationKey> = {
    sudo: "waits.part.rights",
    "systemd units": "waits.part.systemd",
    "launchd jobs": "waits.part.launchd",
    "background loops": "waits.part.programs",
    "running processes": "waits.part.programs",
    crontab: "waits.part.crontab",
    "init.d scripts": "waits.part.startup",
    "/etc/rc.local": "waits.part.startup",
    "downloaded scripts": "waits.part.scripts",
    "the text of downloaded scripts": "waits.part.scripts",
    Docker: "waits.part.docker",
    "the one-command install's files": "waits.part.ownFiles",
    "known_hosts files": "waits.part.knownHosts",
    processes: "waits.part.programs",
    "scheduled tasks": "waits.part.tasks",
    services: "waits.part.services",
    "run keys": "waits.part.startup",
    "startup folders": "waits.part.startup",
    docker: "waits.part.docker",
    scripts: "waits.part.scripts",
    keys: "waits.part.keys",
    carrier: "waits.part.ownFiles",
    "stop script": "waits.part.ownFiles",
};

export interface Says {
    key: TranslationKey;
    accounts: string[];
    /** 正在做的那個檔。/ The file at hand. */
    name: string;
    part: TranslationKey | null;
    /** 第幾個，共幾個（`null` = 不知道）；只有一個就不說。/ Which one of how many (`null`: not known); not said when there is only one. */
    count: { n: number; of: number | null } | null;
    /** 正在做的那個檔傳了多少。/ How much of the file at hand has been sent. */
    bytes: { n: number; of: number } | null;
    /** 全部做了多少，0 到 1；說不出來就沒有。/ How much of it all is done, 0 to 1; `null` when that can't be told. */
    done: number | null;
}

const number = (value: unknown) => (typeof value === "number" ? value : null);

/** 做了多少。輪到的那個算上它傳了的部分；裝置自己複製一個檔，看不到做了多少。/ How much is done. The one at hand counts by what of it was sent; one file the device copies by itself can't be told. */
function doneOf(bar: Words["bar"], n: number | null, of: number | null, bytes: Says["bytes"]): number | null {
    if (!bar || n === null || of === null || (of < 2 && !bytes)) return null;
    return (bar === "done" ? n : n - 1 + (bytes ? bytes.n / bytes.of : 0)) / of;
}

export function waitSays(what: WaitFor, step: ToldStep | null): Says {
    const { start, steps, bar, soFar } = WAITS[what];
    const named = step?.accounts ?? step?.account;
    const accounts = (Array.isArray(named) ? named : [named]).filter((a): a is string => typeof a === "string");
    const part = (typeof step?.part === "string" && PARTS[step.part]) || null;
    const says = step ? steps[step.step] : undefined;
    const name = typeof step?.name === "string" ? step.name : "";
    const key = ((accounts.length > 0 || name) && ((part && says?.part) || says?.named)) || says?.plain;
    if (!key) return { key: start, accounts, name, part, count: null, bytes: null, done: null };
    const [n, sent, size] = [number(step?.n), number(step?.bytes), number(step?.total)];
    // 數完之後又多出來的也算進去。/ What was added since the count is counted in.
    const of = number(step?.of) === null ? null : Math.max(number(step?.of) ?? 0, n ?? 0);
    const bytes = sent !== null && size ? { n: sent, of: Math.max(size, sent) } : null;
    return { key, accounts, name, part, count: n !== null && (of === null ? !!soFar : of > 1) ? { n, of } : null, bytes, done: doneOf(bar, n, of, bytes) };
}
