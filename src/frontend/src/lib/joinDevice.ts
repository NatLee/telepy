/**
 * 一行指令：「通道要在哪裡執行？」的選擇（建立頁的第一題）。一格 = 一種地方：四種系統、Docker / Compose、其他 Unix。
 * Docker 跟系統並排：有 Docker 的 NAS 主人找的是「Docker」，不一定知道底下是哪個 Linux。
 * 選擇只決定給哪一行指令（票與 token 都一樣），所以產生指令之後還能改。純函式，有測試。
 * The one-command join's first question, "where will the tunnel run?": one tile per kind of place — the systems, Docker /
 * Compose, other Unix. Docker sits beside the systems because the owner of a NAS with Docker looks for "Docker" and may
 * not know which Linux is under it. The choice only decides which command is shown (the ticket and its token are the
 * same), so it can still change after the command was made. Pure, tested.
 */
import type { PlatformId } from "./devicePlatforms.ts";
import type { JoinKind } from "./joinScript.ts";

export type JoinDevice = "linux" | "macos" | "openwrt" | "windows" | "docker" | "unix";

/** 畫面上的順序。/ In display order. */
export const JOIN_DEVICES: JoinDevice[] = ["linux", "macos", "openwrt", "windows", "docker", "unix"];

export interface JoinChoice {
    device: JoinDevice;
    /** 只有 Docker 用得到。/ Only Docker uses it. */
    container: "docker" | "compose";
    /** 只有能選的系統用得到（{@link asksSudo}）。/ Only the systems that ask use it. */
    sudo: boolean;
}

export const DEFAULT_CHOICE: JoinChoice = { device: "linux", container: "docker", sudo: true };

/** 要不要問 sudo：OpenWrt 登入就是 root、Windows 看視窗、容器由 Docker 顧著，都不必問。
 * Whether sudo is a question: an OpenWrt login is root, on Windows the window decides, and Docker keeps a container up. */
export const asksSudo = (d: JoinDevice): boolean => d === "linux" || d === "macos" || d === "unix";

/** 這個選擇的指令是哪一種。/ Which kind of command the choice gives. */
export function kindOf(c: JoinChoice): JoinKind {
    switch (c.device) {
        case "openwrt":
        case "windows":
            return c.device;
        case "docker":
            return c.container;
        default:
            return "posix";
    }
}

/** 這個選擇的指令帶不帶 sudo。/ Whether the choice's command carries sudo. */
export const usesSudo = (c: JoinChoice): boolean => asksSudo(c.device) && c.sudo;

/** 平台表的一格 → 這裡的一格（樹莓派就是 Linux）。/ A platform of the table → its tile here (a Raspberry Pi is Linux). */
export const joinDeviceOf = (p: PlatformId): JoinDevice => (p === "raspberrypi" ? "linux" : p);

/** 記住的是裝置與容器的種類，不記 sudo：那是每台裝置自己的事。/ Remembered: the device and the kind of container, never
 * sudo, which belongs to each device. */
export const storedChoice = (c: JoinChoice): string => (c.device === "docker" ? c.container : c.device);

/** 讀回記住的選擇；看不懂就是預設。/ Read it back; anything unknown is the default. */
export function parseChoice(stored: string | null | undefined): JoinChoice {
    if (stored === "docker" || stored === "compose") return { ...DEFAULT_CHOICE, device: "docker", container: stored };
    const device = JOIN_DEVICES.find((d) => d === stored);
    return device ? { ...DEFAULT_CHOICE, device } : DEFAULT_CHOICE;
}
