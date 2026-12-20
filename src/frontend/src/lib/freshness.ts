/**
 * 回應的新舊：每個請求出發時拿一個號碼（`take`），回應只有比已套用的更新才套用（`accept`）；`reset` 讓之前發出的
 * 全部作廢（換台、重開，以及每個成功的變更——它完成前發出的讀取已經不代表裝置現況）。晚到的舊回應就不會把新資料
 * 蓋回去。`wanted` = 這個請求的回應還算數（它失敗了要不要在意）。純邏輯，`freshness.test.ts`。
 * Which answer is newest: each request takes a number when it starts (`take`), and an answer is applied only when
 * newer than what is applied (`accept`); `reset` voids everything sent before (another device, reopening, and every
 * change that went through — a read sent before it finished no longer describes the device). A late older answer
 * can then never put old data back. `wanted` = this request's answer still counts (for deciding whether its failure
 * matters). Pure, tested in `freshness.test.ts`.
 */
export interface Freshness {
    take(): number;
    accept(n: number): boolean;
    wanted(n: number): boolean;
    /** 回答有沒有作廢掉還在路上的讀取（有的話它要讀的別處變更還沒讀到，該再讀一次）。/ Whether a read still on its way
     *  was voided (if so, what it was going to bring from elsewhere is still unread: read again). */
    reset(): boolean;
}

export function freshness(): Freshness {
    let issued = 0;
    let applied = 0;
    return {
        take: () => ++issued,
        accept: (n) => {
            if (n <= applied) return false;
            applied = n;
            return true;
        },
        wanted: (n) => n > applied,
        reset: () => {
            const voided = issued > applied;
            applied = issued;
            return voided;
        },
    };
}
