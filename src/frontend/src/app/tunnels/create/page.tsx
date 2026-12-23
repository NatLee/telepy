"use client";

/**
 * 建立新通道精靈頁：進度列 + 活拓撲圖（目前在做什麼）+ 步驟內容 + 「為什麼」說明卡。
 * Create-tunnel wizard page: progress, a live topology (what is happening now), the step itself and a "why" card.
 */
import React, { useState } from "react";
import { Cable, ListChecks, Terminal } from "lucide-react";
import { useCreateTunnelWizard, type WizardStep } from "@/hooks/useCreateTunnelWizard";
import { useDeviceJoin } from "@/hooks/useDeviceJoin";
import { useJoinChoice } from "@/hooks/useJoinChoice";
import { useStoredOnce } from "@/hooks/useStoredOnce";
import { joinDeviceOf, type JoinDevice } from "@/lib/joinDevice";
import { JoinCommandCard, JoinForm, JoinProgress, JoinWhy } from "@/components/tunnels/JoinPanel";
import { Segmented } from "@/components/ui/segmented";
import { SupportedDevices } from "@/components/tunnels/SupportedDevices";
import { PageHeader } from "@/components/layout/PageHeader";
import { FoldAway } from "@/components/tunnels/CreateWizardSteps/parts";
import { WizardStepper } from "@/components/tunnels/CreateWizardSteps/WizardStepper";
import { SetupDiagram } from "@/components/tunnels/CreateWizardSteps/SetupDiagram";
import { WhyPanel } from "@/components/tunnels/CreateWizardSteps/WhyPanel";
import { StepDevice } from "@/components/tunnels/CreateWizardSteps/StepDevice";
import { StepAccounts } from "@/components/tunnels/CreateWizardSteps/StepAccounts";
import { StepAuthorize } from "@/components/tunnels/CreateWizardSteps/StepAuthorize";
import { StepConnect } from "@/components/tunnels/CreateWizardSteps/StepConnect";
import { StepVerify } from "@/components/tunnels/CreateWizardSteps/StepVerify";
import { useI18n } from "@/lib/i18n";

/** 產生指令後，畫面與鍵盤焦點帶到那張卡片：表單比它長得多，不帶的話停在頁面中間、看不到指令。只在它出現時一次。
 * Once the command is made, the view and the focus go to its card: the form was much longer, and without this the page is
 * left somewhere in the middle with the command out of sight. Once, when it appears. */
function showCommand(card: HTMLElement | null) {
    if (!card) return;
    card.focus({ preventScroll: true });
    card.scrollIntoView({ block: "start" });
}

const CARD = "rounded-xl border border-border bg-card shadow-card";
type Mode = "command" | "steps";

/** 精靈建好的通道被放棄、改用一行指令時，整頁用新的一輪重來（`key`）：舊通道的指令、帳號與狀態一樣都不留，只帶著名稱。
 * When the wizard's tunnel is given up for the one command, the page starts a new round (`key`): nothing of the old
 * tunnel stays (its commands, accounts, state), only the name comes along. */
export default function CreateTunnelPage() {
    const [round, setRound] = useState({ n: 0, name: "" });
    return <CreateTunnel key={round.n} name={round.name} onStartOver={(name) => setRound(({ n }) => ({ n: n + 1, name }))} />;
}

function CreateTunnel({ name, onStartOver }: { name: string; onStartOver: (name: string) => void }) {
    const { t } = useI18n();
    const wizard = useCreateTunnelWizard();
    const join = useDeviceJoin({ name });
    const { choice, setChoice, forgetSudo } = useJoinChoice();
    const { step, created } = wizard;
    const deviceName = created?.name ?? wizard.device.hostName.trim();

    // 一行指令（預設）或逐步精靈；記住上次的選擇。/ One command (default) or the step-by-step wizard; remembered.
    // 記住的模式只在進頁面時讀一次（`useStoredOnce`），之後只有這頁的切換鈕能改：別的分頁改了記住的模式，換不掉這裡
    // 做到一半的指令或精靈。/ The remembered mode is read once when the page opens (`useStoredOnce`); after that only this
    // page's switch changes it, so another tab can't take a command or a wizard that is under way away.
    const [stored, remember] = useStoredOnce("telepy.createMode");
    const [picked, setPicked] = useState<Mode | null>(null);
    const mode: Mode = picked ?? (stored === "steps" ? "steps" : "command");
    const setMode = (m: Mode) => {
        setPicked(m);
        remember(m);
    };
    const commandFor = (device: JoinDevice) => {
        setChoice({ ...choice, device });
        setMode("command");
    };
    /** 從精靈裡面切換：按鈕在頁面中段，回到最上面才看得到 OpenWrt 已經選好。/ Switching from inside the wizard: the button
     * is halfway down the page, and OpenWrt being picked is only in view from the top. */
    const routerCommand = () => {
        commandFor("openwrt");
        window.scrollTo({ top: 0 });
    };
    // 精靈開始後（已建立通道）就不再顯示切換。/ Hide the switch once the wizard created a tunnel.
    const showModes = !created && !join.ticket && !join.form.creating && !wizard.device.creating;

    // 一行指令模式的拓撲圖：註冊前 = 裝置把金鑰交給 Telepy；之後 = 連線 / 驗證。
    // The diagram in command mode: before registration the device hands its key over; then connect / verify.
    const jt = join.ticket;
    const joinStep: WizardStep = !jt || jt.phase === "waiting" ? 1 : jt.phase === "registered" ? 4 : 5;
    const joinConnected = !!jt && (jt.phase === "connected" || jt.phase === "verified" || (jt.phase === "failed" && !!jt.tunnel_id));

    return (
        <div className="mx-auto max-w-5xl space-y-6 pb-12 animate-fade-in-up">
            <PageHeader
                icon={<Cable />}
                title={t("wizard.title")}
                description={mode === "command" ? t("join.pageSubtitle") : t("wizard.subtitle")}
                back={{ href: "/tunnels", label: t("tunnelPage.backToList") }}
            />

            {showModes && (
                // 放不下時標籤換行：以前在自己這一列裡捲動，捲軸藏著，看起來像第二個分頁被切掉（日文 1024 px、130 %）。
                // A label wraps when the row does not fit: it used to scroll in its own row with the scrollbar hidden, which
                // looked like the second tab was cut off (Japanese, 1024 px at 130 %).
                <div>
                    <Segmented<Mode>
                        kind="tabs"
                        wrap
                        value={mode}
                        onChange={setMode}
                        options={[
                            { value: "command", label: t("join.mode.command"), icon: <Terminal size={14} /> },
                            { value: "steps", label: t("join.mode.steps"), icon: <ListChecks size={14} /> },
                        ]}
                    />
                </div>
            )}
            {/* 逐步的腳本適用哪些機器；一行指令那邊是表單的第一題。/ Which machines the step-by-step scripts fit; for the one
                command that is the form's first question. */}
            {showModes && mode === "steps" && (
                <SupportedDevices onCommand={(id) => commandFor(joinDeviceOf(id))} />
            )}

            {mode === "command" ? (
                <div>
                    {/* 先回答「要哪一行指令」，圖在下面：以前圖和說明卡擋在表單前，手機要捲過兩個畫面才到第一題。
                        The question first, the picture under it: the diagram and the side card used to stand before the form,
                        and on a phone the first question was two screens down. */}
                    {!jt ? (
                        // 兩欄看的是這一欄自己的寬度，不是視窗：顯示大小 130 % 時側欄與右欄都變寬，視窗斷點把面板擠到約 190 px。
                        // 44rem = 100 % 時正好是以前 lg 在 1024 px 的寬度。右欄 sticky 在 4rem 高的頁首下面（top-20）。
                        // Two columns by this column's own width, not the window's: at a 130 % display size the sidebar and side
                        // card grow, and a window breakpoint squeezed the panel to about 190 px. 44rem is, at 100 %, exactly the
                        // width `lg` gave at 1024 px. The side card sticks below the 4rem header (top-20).
                        <div className="@container mb-6">
                            <div className="grid grid-cols-1 items-start gap-6 @[44rem]:grid-cols-[minmax(0,1fr)_19rem]">
                                <section className={`${CARD} p-4 sm:p-6`}>
                                    <JoinForm join={join} choice={choice} onChoice={setChoice} />
                                </section>
                                <div className="@[44rem]:sticky @[44rem]:top-20">
                                    <JoinWhy />
                                </div>
                            </div>
                        </div>
                    ) : (
                        // 裝置註冊後指令用掉了：收起來，進度跟著往上移，不是突然跳上去。
                        // Once the device registers the command is used: it folds away and the progress slides up, it does not jump.
                        <FoldAway key={jt.id} open={jt.phase === "waiting"}>
                            <section ref={showCommand} tabIndex={-1} className={`${CARD} mb-6 scroll-mt-20 p-4 outline-none sm:p-6`}>
                                <JoinCommandCard join={join} choice={choice} onChoice={setChoice} />
                            </section>
                        </FoldAway>
                    )}
                    <section className={`${CARD} space-y-6 p-4 sm:p-6`}>
                        <SetupDiagram
                            variant="join"
                            step={joinStep}
                            deviceName={jt?.tunnel_name ?? jt?.name ?? join.form.name.trim()}
                            sshPort={String(jt?.ssh_port ?? 22)}
                            reversePort={jt?.reverse_port ?? null}
                            accounts={jt?.username ? [jt.username] : []}
                            connected={joinConnected}
                            rttMs={join.rttMs}
                            allLoginsOk={jt?.phase === "verified"}
                        />
                        <JoinProgress join={join} choice={choice} onAnother={forgetSudo} />
                    </section>
                </div>
            ) : (
            <>
            <section className={`${CARD} space-y-6 p-4 sm:p-6`}>
                <WizardStepper wizard={wizard} />
                {/* 圖只跟著上面的步驟走，不另外播一套編號的原理。/ The scene follows the stepper above; no numbered sequence of its own. */}
                <SetupDiagram
                    variant="wizard"
                    step={step}
                    deviceName={deviceName}
                    sshPort={wizard.device.sshPort}
                    reversePort={created?.reversePort ?? null}
                    accounts={wizard.accounts.list.map((a) => a.username)}
                    connected={wizard.connected}
                    rttMs={wizard.rttMs}
                    allLoginsOk={wizard.verify.allLoginsOk}
                />
            </section>

            {/* 同上：看這一欄的寬度。/ As above: by this column's width. */}
            <div className="@container">
            <div className="grid grid-cols-1 items-start gap-6 @[44rem]:grid-cols-[minmax(0,1fr)_19rem]">
                <section key={step} className={`${CARD} p-4 animate-fade-in-up sm:p-6`} aria-live="off">
                    {step === 1 && <StepDevice wizard={wizard} onRouter={() => {
                        // 自己打的名稱帶過去（從公鑰註解猜的不帶）。/ A typed name comes along, one guessed from the key's comment does not.
                        if (wizard.device.typedName) join.form.setName(wizard.device.typedName);
                        routerCommand();
                    }} />}
                    {step === 2 && <StepAccounts wizard={wizard} />}
                    {step === 3 && <StepAuthorize wizard={wizard} />}
                    {step === 4 && (
                        <StepConnect
                            wizard={wizard}
                            onRouter={async () => {
                                if (!created || !(await wizard.discard())) return;
                                routerCommand();
                                onStartOver(created.name);
                            }}
                        />
                    )}
                    {step === 5 && <StepVerify wizard={wizard} />}
                </section>
                {/* 手機上「為什麼」放在步驟內容上方；桌面在右側並跟著捲動。/ Above the step on phones; a sticky side card on desktop. */}
                <div className="order-first @[44rem]:order-none @[44rem]:sticky @[44rem]:top-20">
                    <WhyPanel step={step} />
                </div>
            </div>
            </div>
            </>
            )}
        </div>
    );
}
