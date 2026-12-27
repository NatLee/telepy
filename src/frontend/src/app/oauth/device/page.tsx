"use client";

/**
 * 用代碼登入 CLI（RFC 8628 device flow）：另一台電腦上的 `telepy login` 印出這個網址和一組代碼，在任何裝置上登入、
 * 打代碼、核可。樣子跟授權頁一樣（網站設定 → 登入 → 授權頁）；防釣魚的提醒在每一步、每種樣子都看得到。網址上帶的代碼
 * 一律不用（`?user_code=` / `?code=`）：要自己打。網站設定「用代碼登入 CLI」關著時，查代碼會說沒開放。
 * Sign the CLI in with a code (RFC 8628 device flow): `telepy login` on another computer prints this address and a
 * code; sign in on any device, type the code, approve. The look is the approval page's (Site settings → Sign-in →
 * approval page); the anti-phishing warning shows on every step in every look. A code in the URL is never used
 * (`?user_code=` / `?code=`): it is always typed. With the "Sign in to the CLI with a code" setting off, the lookup
 * says so.
 */
import React from "react";
import { ConfirmationNote } from "@/components/auth/ConfirmationNote";
import { SignInPending } from "@/components/auth/DiscreetShell";
import { EnrollmentGate } from "@/components/auth/EnrollmentGate";
import { ConsentFrame } from "@/components/oauth/ConsentScreen";
import { CodeEntry, DEVICE_APP_NAME, DeviceRequestForm, DeviceResult } from "@/components/oauth/DeviceSections";
import { useDeviceConsent } from "@/hooks/useDeviceConsent";
import { useSignInLook } from "@/hooks/useSignInLook";
import { useAuth } from "@/lib/auth";
import { useI18n } from "@/lib/i18n";

export default function OAuthDevicePage() {
    const { t } = useI18n();
    const { isAuthenticated, isLoading } = useAuth();
    const look = useSignInLook();
    const { state, actions, reauthDialog } = useDeviceConsent();

    // 還沒登入（正要被送去 /login）或還不知道樣子：只畫空外框。/ Signed out or the look unknown yet: the empty frame only.
    if (isLoading || !isAuthenticated || !look) return <SignInPending />;

    // 管理員要求兩步驟而帳號還沒設好：先設定，完成後再查一次代碼。/ Required two-step setup first, then the lookup again.
    if (state.enrollMissing) return <EnrollmentGate missing={state.enrollMissing} onDone={actions.enrollmentDone} />;

    const style = look.consentStyle;
    const { step, request, result } = state;
    return (
        <ConsentFrame style={style} message={look.message} step={step === "result" ? 2 : 1} appName={DEVICE_APP_NAME} asideBody={t("oauth.device.panelBody")}>
            {step === "result" ? (
                <DeviceResult approved={result === "approved"} onAnother={actions.startOver} />
            ) : step === "request" && request ? (
                <>
                    <DeviceRequestForm state={{ ...state, request }} actions={actions} surface={style === "standard" ? "background" : "card"} />
                    {reauthDialog}
                </>
            ) : (
                <>
                    {/* 設定第二因素時去單一登入確認回來：代碼不放進網址，所以要再打一次。/ Back from confirming with single
                        sign-on during the setup: a code never goes into the address, so it has to be typed again. */}
                    <ConfirmationNote className="mb-6">{t("security.prove.codeAgain")}</ConfirmationNote>
                    <CodeEntry
                        code={state.code}
                        letters={state.codeLetters}
                        canLookup={state.canLookup}
                        looking={state.looking}
                        error={state.codeError}
                        onInput={actions.onCodeInput}
                        onSubmit={actions.lookup}
                    />
                </>
            )}
        </ConsentFrame>
    );
}
