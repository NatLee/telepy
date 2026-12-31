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
export type WaitFor = "survey" | "keySync" | "facts";

/** 一步的句子：`plain` 不提帳號，`named` 有帳號，`part` 再加上正在看哪一部分。/ A step's sentence: `plain` names no account, `named` does, `part` also says which part is being looked at. */
interface Sentences {
    plain?: TranslationKey;
    named?: TranslationKey;
    part?: TranslationKey;
}

export const WAITS: Record<WaitFor, { start: TranslationKey; hint: TranslationKey; count?: TranslationKey; steps: Record<string, Sentences> }> = {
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
    part: TranslationKey | null;
    /** 第幾個，共幾個；只有一個就不說。/ Which one of how many; not said when there is only one. */
    count: { n: number; of: number } | null;
}

export function waitSays(what: WaitFor, step: ToldStep | null): Says {
    const { start, steps } = WAITS[what];
    const named = step?.accounts ?? step?.account;
    const accounts = (Array.isArray(named) ? named : [named]).filter((a): a is string => typeof a === "string");
    const part = (typeof step?.part === "string" && PARTS[step.part]) || null;
    const says = step ? steps[step.step] : undefined;
    const key = (accounts.length > 0 && ((part && says?.part) || says?.named)) || says?.plain;
    const [n, of] = [step?.n, step?.of];
    return {
        key: key || start,
        accounts,
        part,
        count: key && typeof n === "number" && typeof of === "number" && of > 1 ? { n, of } : null,
    };
}
