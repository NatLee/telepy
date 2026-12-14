/**
 * 金鑰「來源」的版本：金鑰區裡任何會改變「一把金鑰怎麼到一台裝置」的寫入（存金鑰、直接加入 / 拿掉、裝置面板的變更、
 * 群組的變更），進行中時算「正在寫」，完成（成功）時版本加一。依賴來源判斷的東西（裝置面板、金鑰詳細資訊、矩陣）記著
 * 自己的資料是在哪一版開始讀的；落後或有寫入進行中就先鎖住、並且自動重讀。放在 React 外面（模組層級），金鑰區整個
 * 卸載（例如關回通道清單）再從瀏覽紀錄回來時仍然記得。純邏輯，`sourceVersion.test.ts`。
 * The version of key "sources": any write in the keys area that can change how a key reaches a device (saving a key,
 * direct add / remove, a device panel change, a group change) counts as "writing" while it runs and bumps the version
 * when it succeeds. Whatever judges by source (device panel, key details, matrix) remembers which version its data's
 * read started under; behind, or with a write running, it locks and re-reads by itself. Kept outside React (module
 * level), so it survives the whole keys area unmounting (closing back to the tunnel list) and returning through
 * history. Pure, tested in `sourceVersion.test.ts`.
 */

export interface SourceState {
    writes: number;
    version: number;
}

export interface SourceStore {
    /** 開始一筆寫入；回傳的函式在結束時呼叫一次（`changed` = 成功了、來源可能變了）。/ Start a write; call the returned function once when it ends. */
    begin(): (changed: boolean) => void;
    /** 不是寫入，但要大家重讀一次（例如可能有別的分頁改過）。/ Not a write, but everyone should read again (another tab may have changed things). */
    touch(): void;
    get(): SourceState;
    subscribe(onChange: () => void): () => void;
}

export function createSourceStore(): SourceStore {
    let state: SourceState = { writes: 0, version: 0 };
    const subs = new Set<() => void>();
    const set = (next: SourceState) => {
        state = next;
        for (const s of subs) s();
    };
    return {
        begin() {
            set({ ...state, writes: state.writes + 1 });
            let done = false;
            return (changed: boolean) => {
                if (done) return;
                done = true;
                set({ writes: Math.max(0, state.writes - 1), version: changed ? state.version + 1 : state.version });
            };
        },
        touch() {
            set({ ...state, version: state.version + 1 });
        },
        get: () => state,
        subscribe(onChange) {
            subs.add(onChange);
            return () => {
                subs.delete(onChange);
            };
        },
    };
}

/** 讀到的資料夠不夠新：沒有寫入在跑，而且是在最新一版（或之後）開始讀的。/ Whether data is fresh enough. */
export function sourceFresh(state: SourceState, readVersion: number): boolean {
    return state.writes === 0 && readVersion >= state.version;
}

/** 整個網站共用的那一份。/ The one shared by the whole site. */
export const sourceStore: SourceStore = createSourceStore();
