"use client";

import React, { createContext, useContext, useEffect, useMemo, useRef, useState } from "react";
import { useAuth } from "@/lib/auth";
import { useRouter, usePathname } from "next/navigation";
import { Sidebar } from "./Sidebar";
import { Header } from "./Header";
import { useKeySourcesFollow } from "@/hooks/useKeySourcesFollow";
import { useNotificationWebSocket, type SocketPhase } from "@/lib/websocket";
import { useDesktopNotifications } from "@/hooks/useDesktopNotifications";
import { EnrollmentGate } from "@/components/auth/EnrollmentGate";
import { SessionEndedNotice } from "@/components/layout/SessionEndedNotice";
import { NewSignInNotice } from "@/components/layout/NewSignInNotice";
import { LanAlertNotice } from "@/components/network/LanAlertNotice";
import { WebhookPausedNotice } from "@/components/webhooks/WebhookPausedNotice";
import { TapiVisits } from "@/components/brand/TapiVisits";
import { CarrierNotice } from "@/components/health/CarrierNotice";
import { RegistrationNotice } from "@/components/users/RegistrationNotice";
import { StepUpProvider } from "@/components/auth/StepUpProvider";
import { CommandApprovalCenter, CommandApprovalsProvider } from "@/components/commands/CommandApprovals";
import { FeatureOffNotice } from "@/components/access/FeatureOffNotice";
import { featuresForPath, hasFeature } from "@/lib/features";
import { loginPathFor } from "@/lib/oauthFlow";

type NotificationWsStatus = {
    isConnected: boolean;
    phase: SocketPhase;
    /** 已收到的訊息數，每多一則代表剛有更新進來。/ Messages received; each increment means an update just arrived. */
    messageCount: number;
    reconnect: () => void;
};

/** Context exposing the notification WebSocket connection status */
const NotificationWsContext = createContext<NotificationWsStatus>({
    isConnected: false,
    phase: { state: "connecting" },
    messageCount: 0,
    reconnect: () => {},
});
export const useNotificationWsStatus = () => useContext(NotificationWsContext);

export function AppLayout({ children }: { children: React.ReactNode }) {
    const { isAuthenticated, isLoading, user } = useAuth();
    const missing = user?.mfa_missing ?? [];
    // 管理員要求兩步驟而帳號還沒設好 → 設定畫面；設好後等使用者按「繼續」才放行（見 EnrollmentGate）。
    // Required factors missing → the enrollment gate, held until the user presses Continue.
    const [gated, setGated] = useState(false);
    if (missing.length > 0 && !gated) setGated(true);
    if (!user && gated) setGated(false);
    const router = useRouter();

    // Establish global notification websocket when logged in
    const { isConnected, phase, messageCount, reconnect } = useNotificationWebSocket();
    // 背景分頁的桌面通知（偏好設定裡每台瀏覽器自己開）。/ Desktop notifications for background tabs (opt-in per browser).
    useDesktopNotifications();
    // 金鑰的來源在別處變了（另一個分頁、CLI、分享）：共用的來源版本加一，每一頁照它判斷的畫面都重讀。
    // Key sources changed elsewhere (another tab, the CLI, a share): bump the shared source version, and whatever
    // judges by it on any page reads again.
    useKeySourcesFollow(isConnected);
    const wsStatus = useMemo(
        () => ({ isConnected, phase, messageCount, reconnect }),
        [isConnected, phase, messageCount, reconnect],
    );
    const pathname = usePathname();
    const isTerminalPage = pathname?.startsWith("/tunnels/terminal");
    // 這一頁屬於管理員替這個人關掉的功能 → 說明代替頁面（API 本來就會拒絕）。/ A page of a feature turned off → a notice instead.
    const pageFeatures = featuresForPath(pathname);
    const featureOff = pageFeatures.length > 0 && user && !pageFeatures.some((f) => hasFeature(user, f)) ? pageFeatures[0] : null;

    // 沒登入就打開的網址（例如 `telepy keys add` 開的「新增金鑰」）：登入完回到它。這一頁登入過、後來登出 / 過期的
    // 照舊回一般登入頁（401 自己會處理同意頁）。
    // A link opened while signed out (e.g. the add-key page `telepy keys add` opens) comes back after signing in. A page
    // that was signed in and then signed out / expired goes to the plain sign-in page as before.
    const wasSignedIn = useRef(false);
    useEffect(() => {
        if (isAuthenticated) wasSignedIn.current = true;
        if (!isLoading && !isAuthenticated) {
            router.push(wasSignedIn.current ? "/login" : loginPathFor(window.location.pathname + window.location.search));
        }
    }, [isAuthenticated, isLoading, router]);

    if (isLoading) {
        return (
            <div className="min-h-screen bg-background flex items-center justify-center">
                <div className="size-8 rounded-full border-2 border-border border-t-primary animate-spin" aria-hidden></div>
            </div>
        );
    }

    if (!isAuthenticated) {
        return null; // Will redirect in useEffect
    }

    if (gated) {
        return (
            <NotificationWsContext.Provider value={wsStatus}>
                <EnrollmentGate missing={missing} onDone={() => setGated(false)} />
            </NotificationWsContext.Provider>
        );
    }

    return (
        <NotificationWsContext.Provider value={wsStatus}>
            <CommandApprovalsProvider>
            <div className="flex min-h-screen w-full bg-background font-sans">
                {/* 敏感隧道的「確認是你」流程（REST 403 / WebSocket 4008 時開）。/ Step-up prompts for sensitive tunnels. */}
                <StepUpProvider />
                {/* 有人結束了你的 session 時提醒。/ A heads-up when someone ends one of your sessions. */}
                <SessionEndedNotice />
                {/* 新裝置登入你的帳號時提醒。/ A heads-up when your account signs in from a new device. */}
                <NewSignInNotice />
                <LanAlertNotice />
                <WebhookPausedNotice />
                {/* 裝置載體更新了或更新失敗（只有管理員收得到）。/ Device carriers updated or failed (admins only). */}
                <CarrierNotice />
                {/* 有人註冊、等核准（只有管理員收得到）。/ A sign-up waits for approval (admins only). */}
                <RegistrationNotice />
                {/* 等你核准的指令（任何頁面右下角）。/ Commands waiting for your approval, bottom right on any page. */}
                <CommandApprovalCenter />
                {/* Tapi 偶爾來串門子（彩蛋）。/ Tapi drops by now and then (easter eggs). */}
                <TapiVisits />
                <Sidebar />
                <div className="relative flex flex-col flex-1 w-full min-w-0">
                    <Header />
                    <main className={`flex-1 w-full ${isTerminalPage && !featureOff ? 'p-0 flex flex-col' : 'mx-auto max-w-[1600px] px-4 sm:px-6 lg:px-8 py-6 sm:py-8'}`}>
                        {featureOff ? <FeatureOffNotice feature={featureOff} /> : children}
                    </main>
                </div>
            </div>
            </CommandApprovalsProvider>
        </NotificationWsContext.Provider>
    );
}
