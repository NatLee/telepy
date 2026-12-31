/**
 * 靠通知保持最新的東西，漏了通知就會一直停在舊的：每個用 `useNotificationHandlers` 的檔案都要處理 `NOTICES_MISSED`
 * （重讀一次），或寫在下面，說為什麼不用。`useOnlinePorts` 自己會重問，只用它的頁面不必再做什麼。
 * Whatever notices keep current stays old when one is missed: every file with `useNotificationHandlers` handles
 * `NOTICES_MISSED` (reads once more) or is below with the reason it does not. `useOnlinePorts` asks again by itself, so a
 * page that only uses it has nothing to do.
 */
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const SRC = join(import.meta.dirname, "..");

/** 不重讀的，與原因。/ Those that read nothing again, and why. */
const NOTHING_TO_READ: Record<string, string> = {
    "components/auth/StepUpProvider.tsx": "a question for the person at this moment; asked again by the next refused request",
    "components/groups/GroupsPageView.tsx": "its list is usePersonalGroups, which reads again",
    "components/health/CarrierNotice.tsx": "a passing message; the state is useCarriers, which reads again",
    "components/layout/AccountNotices.tsx": "passing messages",
    "components/layout/SessionEndedNotice.tsx": "a passing message; what ended closes its own connection",
    "components/network/LanAlertNotice.tsx": "a passing message; the network page reads again",
    "components/tunnels/RemoteBrowserPanel.tsx": "the steps of a start under way; the answer to the start says how it ended",
    "components/webhooks/WebhookPausedNotice.tsx": "a passing message; the webhooks page reads again",
    "hooks/useBulkConfig.ts": "follows the version useKeySourcesFollow raises, on missed notices too",
    "hooks/useDesktopNotifications.ts": "system notifications of what happens now",
    "hooks/useDesktopPage.ts": "only the latency is left to notices, and it is sent again within half a minute",
    "hooks/useDeviceJoin.ts": "asks the server itself every two seconds",
    "hooks/useDeviceKeys.ts": "follows the version useKeySourcesFollow raises, on missed notices too",
    "hooks/useKeysPage.ts": "follows the version useKeySourcesFollow raises, on missed notices too",
};

const sources = readdirSync(SRC, { recursive: true, encoding: "utf8" })
    .map((file) => file.replaceAll("\\", "/"))
    .filter((file) => /\.tsx?$/.test(file) && !file.endsWith(".test.ts"));
const listening = sources.filter((file) => file !== "lib/websocket.ts" && readFileSync(join(SRC, file), "utf8").includes("useNotificationHandlers("));

test("whatever notices keep current is read again when some may have been missed", () => {
    assert.ok(listening.length > 20, "the search for listeners found next to nothing");
    const silent = listening.filter((file) => !readFileSync(join(SRC, file), "utf8").includes("NOTICES_MISSED"));
    assert.deepEqual(silent.filter((file) => !(file in NOTHING_TO_READ)), [], "these files handle notices but not NOTICES_MISSED");
    assert.deepEqual(Object.keys(NOTHING_TO_READ).filter((file) => !silent.includes(file)), [], "these exceptions are not needed any more");
});
