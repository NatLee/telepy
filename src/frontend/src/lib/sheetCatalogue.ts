/**
 * 指令速查的目錄與搜尋（純函式）：速查頁的任務（`forwardRecipes.RECIPES`）加上 telepy CLI 自己的範例
 * （`cliExamples.gen.ts`，由 `src/cli/src/examples/catalogue.rs` 產生）排成一張表，每一項標明哪些工具做得到（telepy / ssh）。
 * 已經是某個任務的 telepy 寫法的範例（`TELEPY_EXAMPLE`）併進那個任務，不重複列。搜尋同時比對三種語言的標題與說明
 * （不管介面是哪種語言）、指令本身與幾個同義詞。
 * The command sheet's catalogue and search (pure): the sheet's tasks (`forwardRecipes.RECIPES`) plus the telepy CLI's
 * own examples (`cliExamples.gen.ts`, generated from `src/cli/src/examples/catalogue.rs`) as one list, each saying which tools can
 * do it (telepy / ssh). An example that already is a task's telepy form (`TELEPY_EXAMPLE`) is folded into that task.
 * The search reads titles and notes in all three languages (whatever the interface language), the commands themselves
 * and a few synonyms.
 */
import type { TranslationKey } from "../locales/en.ts";
import { CLI_EXAMPLES, type CliTopicId } from "./cliExamples.gen.ts";
import { invokedCommands, type CliNeed } from "./cliGuide.ts";
import { fold, queryWords, score, type Field } from "./fuzzy.ts";
import { RECIPES, TELEPY_EXAMPLE, TELEPY_RSYNC_EXAMPLE, recipeWays, type RecipeId, type Way } from "./forwardRecipes.ts";

export type { Way };

export interface CatalogueEntry {
    /** `task:<recipe>` 或 `ex:<example>`。/ `task:<recipe>` or `ex:<example>`. */
    id: string;
    kind: "task" | "example";
    recipe?: RecipeId;
    example?: string;
    topic: CliTopicId;
    ways: Way[];
    title: TranslationKey;
    note?: TranslationKey;
    /** 給搜尋看的其他標題 / 說明（併進來的 CLI 範例）。/ More titles / notes for the search (the folded-in CLI example). */
    alsoKeys: TranslationKey[];
    /** telepy 的指令（範例原文，`<tunnel>` 還沒填）。/ The telepy lines as written in the examples (`<tunnel>` unfilled). */
    lines: string[];
    /** 只給搜尋看的字：ssh 的旗標、同義詞。/ Search-only words: ssh flags, synonyms. */
    keywords: string[];
    /** 範例輸出（`examples/catalogue.rs` 的 `output`；任務沒有）。/ The sample output (`output` in examples/catalogue.rs; tasks have none). */
    output: readonly string[];
    /** 沒有輸出時會發生什麼（`examples/catalogue.rs` 的 `quiet`，`cli.quiet.<kind>`；有輸出或是任務 = 空字串）。/ What happens instead when there is no output (`quiet` in examples/catalogue.rs, `cli.quiet.<kind>`; "" with output or for a task). */
    quiet: string;
    /** 要什麼（scope 或 `ssh-key`，`examples/catalogue.rs` 的 `needs`）。/ What it needs (a scope or `ssh-key`, `needs` in examples/catalogue.rs). */
    needs: readonly CliNeed[];
}

/** 這些 telepy 子指令只是包住系統的 OpenSSH / rsync：單純的 ssh 也做得到。/ These telepy subcommands wrap the system's OpenSSH / rsync, so plain ssh can do the same. */
export const OPENSSH_COMMANDS: readonly string[] = ["ssh", "scp", "sftp", "rsync", "forward"];

/** 任務的同義詞（三種語言都有；標題沒寫到、但人會這樣找的字）。/ Synonyms per task, in all three languages: what people type that the titles don't say. */
export const TASK_KEYWORDS: Record<RecipeId, string[]> = {
    local: ["ssh -L", "port forward", "port forwarding", "tunnel", "轉發", "轉送", "連接埠", "埠", "ポート転送", "フォワード"],
    lan: ["ssh -L", "port forward", "lan", "intranet", "router", "nas", "區網", "內網", "轉發", "ポート転送", "ルーター"],
    socks: ["ssh -D", "socks", "socks5", "proxy", "dynamic", "代理", "翻牆", "プロキシ"],
    remote: ["ssh -R", "reverse", "expose", "share", "反向", "分享", "公開", "リバース"],
    jump: ["ssh -J", "jump", "bastion", "hop", "proxyjump", "跳板", "跳板機", "踏み台"],
    vpn: ["vpn", "all traffic", "everything", "exit node", "route", "tun", "全部流量", "出口", "路由", "全トラフィック"],
    vpnNet: ["vpn", "network", "subnet", "cidr", "route", "tun", "網段", "整個網路", "子網路", "路由", "ネットワーク", "サブネット"],
    copy: ["scp", "rsync", "sftp", "upload", "download", "sync", "上傳", "下載", "同步", "檔案", "アップロード", "ダウンロード", "同期"],
    rustdesk: ["rustdesk", "remote desktop", "21118", "遠端桌面", "リモートデスクトップ"],
};

/** 任務的另一種填法也是 CLI 範例的那幾個（搬檔案選 rsync）：一樣併進任務，不另外列。/ The CLI examples that are a task's other form (copy with rsync): folded into the task too. */
const ALSO_FOLDED: Partial<Record<RecipeId, string[]>> = { copy: [TELEPY_RSYNC_EXAMPLE] };

const example = (id: string) => CLI_EXAMPLES.find((e) => e.id === id);

/**
 * 任務放在哪個主題：它的 telepy 寫法（`TELEPY_EXAMPLE`）在 `examples/catalogue.rs` 的哪個主題就是哪個，不另外寫一份對照（以前
 * 另寫的那份把 VPN 放進「網路與瀏覽器」，CLI 頁卻在「埠轉發」）。
 * A task's topic is the topic of its telepy form in examples/catalogue.rs, never a second table (the old one put VPN under
 * "Network & browser" while the CLI page had it under "Port forwarding").
 */
export function taskTopic(id: RecipeId): CliTopicId {
    const ex = TELEPY_EXAMPLE[id] ? example(TELEPY_EXAMPLE[id]!) : undefined;
    if (!ex) throw new Error(`task ${id} has no telepy example to take its topic from`);
    return ex.topic;
}

/** 整張目錄：任務在前（照速查頁的順序），再來是沒有併進任務的 CLI 範例（照 examples/catalogue.rs 的順序）。/ The whole catalogue: tasks first, then the CLI examples not folded into a task. */
export function catalogue(): CatalogueEntry[] {
    const folded = new Set<string>([...Object.values(TELEPY_EXAMPLE), ...Object.values(ALSO_FOLDED).flat()].filter(Boolean) as string[]);
    const tasks: CatalogueEntry[] = RECIPES.map((r) => {
        const ids = [TELEPY_EXAMPLE[r.id], ...(ALSO_FOLDED[r.id] ?? [])].filter(Boolean) as string[];
        const ex = ids.map(example).filter((e) => e !== undefined);
        return {
            id: `task:${r.id}`,
            kind: "task",
            recipe: r.id,
            topic: taskTopic(r.id),
            ways: recipeWays(r),
            title: r.title,
            alsoKeys: ex.flatMap((e) => [`cli.ex.${e.id}`, `cli.ex.${e.id}Note`] as TranslationKey[]),
            lines: ex.flatMap((e) => [...e.lines]),
            keywords: [r.flag, ...TASK_KEYWORDS[r.id]],
            output: [],
            quiet: "",
            needs: [...new Set(ex.flatMap((e) => e.needs as readonly CliNeed[]))],
        };
    });
    const examples: CatalogueEntry[] = CLI_EXAMPLES.filter((e) => !folded.has(e.id)).map((e) => {
        const commands = e.lines.flatMap((l) => invokedCommands(l));
        return {
            id: `ex:${e.id}`,
            kind: "example",
            example: e.id,
            topic: e.topic,
            ways: commands.length > 0 && commands.every((c) => OPENSSH_COMMANDS.includes(c)) ? ["telepy", "ssh"] : ["telepy"],
            title: `cli.ex.${e.id}` as TranslationKey,
            note: `cli.ex.${e.id}Note` as TranslationKey,
            alsoKeys: [],
            lines: [...e.lines],
            keywords: [],
            output: e.output,
            quiet: e.quiet,
            needs: e.needs as readonly CliNeed[],
        };
    });
    return [...tasks, ...examples];
}

export type Dictionaries = Record<string, Partial<Record<TranslationKey, string>>>;

export interface SearchFilter {
    way?: Way | null;
    topic?: CliTopicId | null;
}

export interface SearchHit {
    entry: CatalogueEntry;
    score: number;
    /** 是靠哪種語言的文字找到的（跟介面語言不同時才有）：結果列會把那一句也顯示出來。/ The language whose text matched, when it isn't the interface's: the row shows that title too. */
    via: string | null;
}

const topicKey = (id: CliTopicId) => `cli.topic.${id}` as TranslationKey;

function fields(entry: CatalogueEntry, dict: Partial<Record<TranslationKey, string>>): Field[] {
    const text = (k: TranslationKey | undefined) => (k ? fold(dict[k] ?? "") : "");
    return [
        { text: text(entry.title), weight: 6 },
        { text: text(entry.note), weight: 2 },
        { text: fold(entry.alsoKeys.map((k) => dict[k] ?? "").join(" · ")), weight: 2 },
        { text: text(topicKey(entry.topic)), weight: 1 },
    ];
}

/**
 * 搜尋：空的查詢 = 全部（照目錄順序）；否則每個詞都要找得到，分數高的在前，同分維持目錄順序。`locale` = 介面語言
 * （同分時優先，`via` 也以它為準）。
 * Search: an empty query lists everything in catalogue order; otherwise every word must be found, best first, ties in
 * catalogue order. `locale` = the interface language (preferred on a tie, and what `via` is relative to).
 */
export function searchCatalogue(entries: CatalogueEntry[], query: string, dicts: Dictionaries, locale: string, filter: SearchFilter = {}): SearchHit[] {
    const pool = entries.filter((e) => (!filter.way || e.ways.includes(filter.way)) && (!filter.topic || e.topic === filter.topic));
    const words = queryWords(query);
    if (words.length === 0) return pool.map((entry) => ({ entry, score: 0, via: null }));
    const locales = [locale, ...Object.keys(dicts).filter((l) => l !== locale)];
    const hits: (SearchHit & { order: number })[] = [];
    pool.forEach((entry, order) => {
        const shared: Field[] = [
            { text: fold(entry.lines.join(" · ")), weight: 4 },
            { text: fold(entry.keywords.join(" · ")), weight: 3 },
        ];
        let best = 0;
        let via: string | null = null;
        for (const l of locales) {
            const s = score(words, [...fields(entry, dicts[l] ?? {}), ...shared]);
            if (s > best) {
                best = s;
                via = l === locale ? null : l;
            }
        }
        // 「靠別的語言找到」只在那個語言自己的標題 / 說明就含有每個詞時才算；靠指令、同義詞或主題名找到的不算
        // （不然結果列會寫出一句跟查詢無關的外語標題）。
        // "Found through another language" only counts when that language's own title / note holds every word; a match
        // by the command, a synonym or the topic name doesn't (the row would show a foreign title unrelated to the query).
        if (via !== null && score(words, fields(entry, dicts[via] ?? {}).slice(0, 3)) === 0) via = null;
        // 同樣找得到時，速查頁的任務（能填空、有圖）排在 CLI 範例前面。/ When both match, the sheet's own tasks (fill-in, illustrated) come before CLI examples.
        if (best > 0) hits.push({ entry, score: entry.kind === "task" ? best * 1.5 : best, via, order });
    });
    hits.sort((a, b) => b.score - a.score || a.order - b.order);
    return hits.map(({ entry, score: s, via }) => ({ entry, score: s, via }));
}

/** 這張目錄裡每個工具做得到幾件事（對照圖的數字）。/ How many entries each tool can do (the comparison's numbers). */
export function wayCounts(entries: CatalogueEntry[]): { telepy: number; ssh: number; both: number; telepyOnly: number } {
    const both = entries.filter((e) => e.ways.includes("ssh") && e.ways.includes("telepy")).length;
    const telepy = entries.filter((e) => e.ways.includes("telepy")).length;
    return { telepy, ssh: entries.filter((e) => e.ways.includes("ssh")).length, both, telepyOnly: telepy - both };
}
