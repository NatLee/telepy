/**
 * 英文字典 — 所有翻譯 key 的唯一來源(source of truth)。
 * English dictionary — the single source of truth for every translation key.
 *
 * 規則 / Rules:
 * - 一個 namespace 一個檔:key「keys.addModalTitle」在 en/keys.ts(以及 zh-TW/keys.ts、ja/keys.ts)。
 *   One file per namespace: the key "keys.addModalTitle" lives in en/keys.ts (and zh-TW/keys.ts, ja/keys.ts).
 * - 新增 UI 字串:先在 en/<namespace>.ts 加 key,再到 zh-TW/ 與 ja/ 的同名檔補齊(缺 key 會編譯錯誤)。
 *   Add the key to en/<namespace>.ts first, then to the same file under zh-TW/ and ja/ (a missing key fails to compile).
 * - 新的 namespace:三個語言各加一個檔,並在 en.ts、zh-TW.ts、ja.ts 各加一行 import 與一行展開(parts.test.ts 會檢查)。
 *   A new namespace: one file per language, plus an import and a spread line in en.ts, zh-TW.ts and ja.ts (parts.test.ts checks it).
 * - {var} 是插值佔位符,翻譯時保留;t() 填字串,tn() 可填 ReactNode(如 <code>)。
 *   {var} placeholders survive translation; t() takes strings, tn() takes ReactNodes.
 */
import { common } from "./en/common.ts";
import { api } from "./en/api.ts";
import { nav } from "./en/nav.ts";
import { admin } from "./en/admin.ts";
import { language } from "./en/language.ts";
import { auth } from "./en/auth.ts";
import { discreet } from "./en/discreet.ts";
import { tapiLook } from "./en/tapiLook.ts";
import { login } from "./en/login.ts";
import { oauth } from "./en/oauth.ts";
import { firstLogin } from "./en/firstLogin.ts";
import { tunnels } from "./en/tunnels.ts";
import { deleteTunnel } from "./en/deleteTunnel.ts";
import { steps } from "./en/steps.ts";
import { geo } from "./en/geo.ts";
import { clientIp } from "./en/clientIp.ts";
import { sessions } from "./en/sessions.ts";
import { waits } from "./en/waits.ts";
import { watch } from "./en/watch.ts";
import { recordings } from "./en/recordings.ts";
import { platforms } from "./en/platforms.ts";
import { tunnelActions } from "./en/tunnelActions.ts";
import { tunnelDetails } from "./en/tunnelDetails.ts";
import { hostKey } from "./en/hostKey.ts";
import { wizard } from "./en/wizard.ts";
import { terminal } from "./en/terminal.ts";
import { flow } from "./en/flow.ts";
import { connect } from "./en/connect.ts";
import { latency } from "./en/latency.ts";
import { kbd } from "./en/kbd.ts";
import { files } from "./en/files.ts";
import { lanFiles } from "./en/lanFiles.ts";
import { browser } from "./en/browser.ts";
import { desktop } from "./en/desktop.ts";
import { remoteView } from "./en/remoteView.ts";
import { prefs } from "./en/prefs.ts";
import { vault } from "./en/vault.ts";
import { scripts } from "./en/scripts.ts";
import { config } from "./en/config.ts";
import { share } from "./en/share.ts";
import { manageUsers } from "./en/manageUsers.ts";
import { keys } from "./en/keys.ts";
import { logs } from "./en/logs.ts";
import { activity } from "./en/activity.ts";
import { mcp } from "./en/mcp.ts";
import { sheet } from "./en/sheet.ts";
import { apps } from "./en/apps.ts";
import { security } from "./en/security.ts";
import { stepUp } from "./en/stepUp.ts";
import { webhooks } from "./en/webhooks.ts";
import { settings } from "./en/settings.ts";
import { siteSettings } from "./en/siteSettings.ts";
import { regDomains } from "./en/regDomains.ts";
import { refusedNames } from "./en/refusedNames.ts";
import { ui } from "./en/ui.ts";
import { network } from "./en/network.ts";
import { lanAuth } from "./en/lanAuth.ts";
import { lanLogin } from "./en/lanLogin.ts";
import { join } from "./en/join.ts";
import { notify } from "./en/notify.ts";
import { commands } from "./en/commands.ts";
import { toolbox } from "./en/toolbox.ts";
import { detach } from "./en/detach.ts";
import { shellHistory } from "./en/shellHistory.ts";
import { signinLook } from "./en/signinLook.ts";
import { groups } from "./en/groups.ts";
import { deviceFacts } from "./en/deviceFacts.ts";
import { deviceInstall } from "./en/deviceInstall.ts";
import { access } from "./en/access.ts";
import { roles } from "./en/roles.ts";
import { adminGroups } from "./en/adminGroups.ts";
import { impact } from "./en/impact.ts";
import { sso } from "./en/sso.ts";
import { scim } from "./en/scim.ts";
import { personalGroups } from "./en/personalGroups.ts";
import { peopleGroups } from "./en/peopleGroups.ts";
import { tokens } from "./en/tokens.ts";
import { machineTokens } from "./en/machineTokens.ts";
import { apiPage } from "./en/apiPage.ts";
import { proxy } from "./en/proxy.ts";
import { cliSignIns } from "./en/cliSignIns.ts";
import { eggs } from "./en/eggs.ts";
import { notFound } from "./en/notFound.ts";
import { about } from "./en/about.ts";
import { cli } from "./en/cli.ts";
import { fwdKinds } from "./en/fwdKinds.ts";
import { tunnelName } from "./en/tunnelName.ts";
import { accountName } from "./en/accountName.ts";
import { notifyPrefs } from "./en/notifyPrefs.ts";
import { health } from "./en/health.ts";
import { settingsEnv } from "./en/settingsEnv.ts";
import { sshHostGate } from "./en/sshHostGate.ts";
import { sshHost } from "./en/sshHost.ts";
import { proxyUrl } from "./en/proxyUrl.ts";
import { addrOpt } from "./en/addrOpt.ts";
import { tidy } from "./en/tidy.ts";
import { carriers } from "./en/carriers.ts";
import { datasets } from "./en/datasets.ts";
import { reach } from "./en/reach.ts";
import { wayIn } from "./en/wayIn.ts";
import { tunnelPage } from "./en/tunnelPage.ts";
import { app } from "./en/app.ts";
import { appName } from "./en/appName.ts";
import { push } from "./en/push.ts";
import { members } from "./en/members.ts";
import { password } from "./en/password.ts";
import { createUser } from "./en/createUser.ts";
import { signUp } from "./en/signUp.ts";
import { registrations } from "./en/registrations.ts";

export const en = {
    ...common,
    ...api,
    ...nav,
    ...admin,
    ...language,
    ...auth,
    ...discreet,
    ...tapiLook,
    ...login,
    ...oauth,
    ...firstLogin,
    ...tunnels,
    ...deleteTunnel,
    ...steps,
    ...geo,
    ...clientIp,
    ...sessions,
    ...waits,
    ...watch,
    ...recordings,
    ...platforms,
    ...tunnelActions,
    ...tunnelDetails,
    ...hostKey,
    ...wizard,
    ...terminal,
    ...flow,
    ...connect,
    ...latency,
    ...kbd,
    ...files,
    ...lanFiles,
    ...browser,
    ...desktop,
    ...remoteView,
    ...prefs,
    ...vault,
    ...scripts,
    ...config,
    ...share,
    ...manageUsers,
    ...keys,
    ...logs,
    ...activity,
    ...mcp,
    ...sheet,
    ...apps,
    ...security,
    ...stepUp,
    ...webhooks,
    ...settings,
    ...siteSettings,
    ...regDomains,
    ...refusedNames,
    ...ui,
    ...network,
    ...lanAuth,
    ...lanLogin,
    ...join,
    ...notify,
    ...commands,
    ...toolbox,
    ...detach,
    ...shellHistory,
    ...signinLook,
    ...groups,
    ...deviceFacts,
    ...deviceInstall,
    ...access,
    ...roles,
    ...adminGroups,
    ...impact,
    ...sso,
    ...scim,
    ...personalGroups,
    ...peopleGroups,
    ...tokens,
    ...machineTokens,
    ...apiPage,
    ...proxy,
    ...cliSignIns,
    ...eggs,
    ...notFound,
    ...about,
    ...cli,
    ...fwdKinds,
    ...tunnelName,
    ...accountName,
    ...notifyPrefs,
    ...health,
    ...settingsEnv,
    ...sshHostGate,
    ...sshHost,
    ...proxyUrl,
    ...addrOpt,
    ...tidy,
    ...carriers,
    ...datasets,
    ...reach,
    ...wayIn,
    ...tunnelPage,
    ...app,
    ...appName,
    ...push,
    ...members,
    ...password,
    ...createUser,
    ...signUp,
    ...registrations,
} as const;

export type TranslationKey = keyof typeof en;
