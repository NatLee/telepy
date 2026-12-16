/**
 * 指令頁左邊那棵樹（純函式）：功能（= CLI 範例的主題，順序照 `examples/catalogue.rs`）→ 它底下能做的每一件事。一件事可以是
 * 填空任務（`forwardRecipes.RECIPES`，排前面）、CLI 範例，或網頁才有的 GitHub Actions 範本。以前任務和「telepy CLI 還能
 * 做的事」是兩份清單，同一個功能出現兩次（「連整個網段」與「整個網段（VPN）」）；現在每個功能只有一列，找的時候只要認名字。
 * The tree on the left of the commands page (pure): a feature (= a topic of the CLI examples, in `examples/catalogue.rs` order)
 * → everything that can be done there. An item is a fill-in task (`forwardRecipes.RECIPES`, listed first), a CLI
 * example, or the web-only GitHub Actions template. Tasks and "More with the telepy CLI" used to be two lists, so a
 * feature showed up twice ("Reach the whole network" and "Whole network (VPN)"); now every feature is one row, found by its name.
 */
import type { TranslationKey } from "../locales/en.ts";
import { CLI_EXAMPLE_TOPICS, type CliTopicId } from "./cliExamples.gen.ts";
import { RECIPE_BY_ID, type RecipeId } from "./forwardRecipes.ts";
import type { CatalogueEntry } from "./sheetCatalogue.ts";

export interface SheetItem {
    /** 目錄的 id（`task:<recipe>` / `ex:<example>`）或 `extra:ciActions`。/ The catalogue id, or `extra:ciActions`. */
    id: string;
    kind: "task" | "example" | "extra";
    topic: CliTopicId;
    title: TranslationKey;
    /** 清單裡用的短名字（沒有就用標題）。/ The short name for the list (the title when there is none). */
    short: TranslationKey;
    recipe?: RecipeId;
    /** 任務的 ssh 旗標（-L、-D…），清單右邊的小字；功能名字已經說了的（VPN）不重複。/ A task's ssh flag (-L, -D…), the small text on the right of its row; not what the feature's name already says (VPN). */
    flag?: string;
    entry?: CatalogueEntry;
}

export interface SheetFeature {
    id: CliTopicId;
    items: SheetItem[];
}

/** 「腳本與 CI」最後那個 GitHub Actions 的 job：檔案範本，CLI 的範例裡沒有。/ The GitHub Actions job at the end of "Scripts & CI": a file template the CLI's examples don't carry. */
export const CI_ACTIONS = "extra:ciActions";

export function sheetTree(entries: readonly CatalogueEntry[]): SheetFeature[] {
    return CLI_EXAMPLE_TOPICS.map((tp) => {
        const here = entries.filter((e) => e.topic === tp.id);
        const items: SheetItem[] = [...here.filter((e) => e.kind === "task"), ...here.filter((e) => e.kind === "example")].map((e) => {
            const def = e.recipe ? RECIPE_BY_ID[e.recipe] : undefined;
            return { id: e.id, kind: e.kind, topic: e.topic, title: e.title, short: def?.short ?? e.title, recipe: e.recipe, flag: def && /^(-|scp$)/.test(def.flag) ? def.flag : undefined, entry: e };
        });
        if (tp.id === "ci") items.push({ id: CI_ACTIONS, kind: "extra", topic: "ci", title: "cli.ex.ciActions", short: "cli.ex.ciActions" });
        return { id: tp.id, items };
    }).filter((f) => f.items.length > 0);
}

export function findItem(tree: readonly SheetFeature[], id: string | null | undefined): SheetItem | null {
    if (!id) return null;
    for (const f of tree) {
        const hit = f.items.find((i) => i.id === id);
        if (hit) return hit;
    }
    return null;
}

/** 一打開頁面看到的那一件事：連結指定的（任務、範例或功能的第一件），不然是「裝置上的服務」。/ What the page opens on: what the link names (a task, an example, or a feature's first item), else "a service on the device". */
export function startItem(tree: readonly SheetFeature[], link: { recipe?: string | null; example?: string | null; topic?: string | null }): SheetItem {
    const named = findItem(tree, link.recipe ? `task:${link.recipe}` : null) ?? findItem(tree, link.example ? `ex:${link.example}` : null);
    if (named) return named;
    const feature = tree.find((f) => f.id === link.topic);
    return feature?.items[0] ?? findItem(tree, "task:local") ?? tree[0].items[0];
}

/** 這個功能的清單往上 / 往下一件（到頭就停）。/ The item before / after in its feature's list (stops at the ends). */
export function neighbour(tree: readonly SheetFeature[], id: string, step: 1 | -1): SheetItem | null {
    const feature = tree.find((f) => f.items.some((i) => i.id === id));
    if (!feature) return null;
    return feature.items[feature.items.findIndex((i) => i.id === id) + step] ?? null;
}

/**
 * telepy CLI 的說明（以前是另一頁 `/tunnels/cli` 的三個分頁）：安裝與登入、所有指令、疑難排解。它們不是「一件事」，
 * 但在同一頁的同一個位置顯示，左邊清單最下面那一組就是它們；網址是 `?guide=<id>`。
 * The telepy CLI's guide (once the three tabs of a page of its own, `/tunnels/cli`): install and sign in, all commands,
 * troubleshooting. They are not items, but they show in the same place on the same page, as the last group of the
 * list on the left; the URL is `?guide=<id>`.
 */
export const GUIDES = ["install", "commands", "help"] as const;
export type GuideId = (typeof GUIDES)[number];

/** 每個說明的名字（清單、選單與標題共用）。/ Each guide's name (shared by the list, the select and the heading). */
export const GUIDE_TITLE: Record<GuideId, TranslationKey> = { install: "sheet.guide.install", commands: "cli.cmds.title", help: "cli.tab.help" };

export function guideOf(value: string | null | undefined): GuideId | null {
    return (GUIDES as readonly string[]).includes(value ?? "") ? (value as GuideId) : null;
}

/**
 * 舊的 CLI 頁網址現在在哪：`?tab=commands|help` 是那個說明，沒有 `tab`（或 `start`）是安裝，`examples` 是「日常」的範例；
 * `tunnel` 留著。
 * Where an old CLI page URL lives now: `?tab=commands|help` is that guide, no `tab` (or `start`) is install, and
 * `examples` is the Everyday examples; `tunnel` is kept.
 */
export function movedCliPage(tab: string | null, tunnel: string | null): string {
    const qs = new URLSearchParams();
    if (tunnel) qs.set("tunnel", tunnel);
    if (tab === "examples") {
        qs.set("way", "telepy");
        qs.set("topic", "everyday");
    } else qs.set("guide", guideOf(tab) ?? "install");
    return `/tunnels/cheatsheet?${qs.toString()}`;
}
