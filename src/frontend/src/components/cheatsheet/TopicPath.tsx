"use client";

/**
 * 一個功能（CLI 範例的主題）的圖示與路徑圖：這類指令從哪裡出發、經過 Telepy 的哪一段、到哪裡。只是說明走哪條路，
 * 所以畫成路線圖（沒有框的站 + 線）；埠轉發用它自己的三條方向圖。資料在 `lib/topicScenes.ts`。
 * A feature's (a CLI example topic's) icon and path diagram: where such a command starts, which part of Telepy it
 * goes through and where it ends. It only says which way they go, so it is a route map (unboxed stops on a line);
 * port forwarding uses its own three-direction diagram. The data is in `lib/topicScenes.ts`.
 */
import React from "react";
import { ArrowRightLeft, Files, HardDrive, Laptop, LogIn, MonitorPlay, Network, Radar, Router, Server, Share2, Terminal, UserRound, Workflow, Wrench, type LucideIcon } from "lucide-react";
import { ForwardKinds } from "@/components/flow/ForwardKinds";
import { FlowLink, FlowPath, FlowStop } from "@/components/flow/PathFlow";
import { useI18n } from "@/lib/i18n";
import type { CliTopicId } from "@/lib/cliExamples.gen";
import { SPOT_TITLE, TOPIC_SCENES, type SceneSpot } from "@/lib/topicScenes";

/** 功能的圖示（左邊清單、選單、對照表共用）。/ A feature's icon (shared by the list, the selects and the comparison table). */
export const TOPIC_ICON: Record<CliTopicId, LucideIcon> = {
    everyday: Terminal,
    forward: ArrowRightLeft,
    vpn: Network,
    many: Server,
    files: Files,
    sessions: MonitorPlay,
    toolbox: Wrench,
    network: Radar,
    share: Share2,
    ci: Workflow,
    setup: LogIn,
};

const SPOT_ICON: Record<Exclude<SceneSpot, "telepy">, LucideIcon> = { you: Laptop, them: UserRound, ci: Workflow, device: HardDrive, devices: Server, lan: Router };

export function TopicPath({ topic }: { topic: CliTopicId }) {
    const { t } = useI18n();
    if (topic === "forward") return <ForwardKinds titled={false} />;
    const scene = TOPIC_SCENES[topic];
    return (
        <FlowPath top>
            {scene.nodes.map((n, i) => (
                <React.Fragment key={i}>
                    {i > 0 && <FlowLink label={t(scene.links[i - 1])} state="ok" rail />}
                    {n.spot === "telepy" ? (
                        <FlowStop brand title="Telepy" sub={t(n.sub)} />
                    ) : (
                        <FlowStop icon={SPOT_ICON[n.spot]} title={t(SPOT_TITLE[n.spot])} sub={t(n.sub)} />
                    )}
                </React.Fragment>
            ))}
        </FlowPath>
    );
}
