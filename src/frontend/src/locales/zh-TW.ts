/**
 * 繁體中文字典。key 以 locales/en.ts 為準;缺 key 會編譯錯誤。
 * Traditional Chinese dictionary. Keys mirror locales/en.ts; missing keys fail to compile.
 *
 * 一個 namespace 一個檔,在這個語言的目錄裡;這裡只把它們合起來。
 * One file per namespace, in this language's directory; this file only puts them together.
 */
import type { TranslationKey } from "./en.ts";
import { common } from "./zh-TW/common.ts";
import { api } from "./zh-TW/api.ts";
import { nav } from "./zh-TW/nav.ts";
import { admin } from "./zh-TW/admin.ts";
import { language } from "./zh-TW/language.ts";
import { auth } from "./zh-TW/auth.ts";
import { discreet } from "./zh-TW/discreet.ts";
import { tapiLook } from "./zh-TW/tapiLook.ts";
import { login } from "./zh-TW/login.ts";
import { oauth } from "./zh-TW/oauth.ts";
import { firstLogin } from "./zh-TW/firstLogin.ts";
import { tunnels } from "./zh-TW/tunnels.ts";
import { deleteTunnel } from "./zh-TW/deleteTunnel.ts";
import { steps } from "./zh-TW/steps.ts";
import { geo } from "./zh-TW/geo.ts";
import { clientIp } from "./zh-TW/clientIp.ts";
import { sessions } from "./zh-TW/sessions.ts";
import { waits } from "./zh-TW/waits.ts";
import { watch } from "./zh-TW/watch.ts";
import { recordings } from "./zh-TW/recordings.ts";
import { platforms } from "./zh-TW/platforms.ts";
import { tunnelActions } from "./zh-TW/tunnelActions.ts";
import { tunnelDetails } from "./zh-TW/tunnelDetails.ts";
import { hostKey } from "./zh-TW/hostKey.ts";
import { wizard } from "./zh-TW/wizard.ts";
import { terminal } from "./zh-TW/terminal.ts";
import { flow } from "./zh-TW/flow.ts";
import { connect } from "./zh-TW/connect.ts";
import { latency } from "./zh-TW/latency.ts";
import { kbd } from "./zh-TW/kbd.ts";
import { files } from "./zh-TW/files.ts";
import { lanFiles } from "./zh-TW/lanFiles.ts";
import { browser } from "./zh-TW/browser.ts";
import { desktop } from "./zh-TW/desktop.ts";
import { remoteView } from "./zh-TW/remoteView.ts";
import { prefs } from "./zh-TW/prefs.ts";
import { vault } from "./zh-TW/vault.ts";
import { scripts } from "./zh-TW/scripts.ts";
import { config } from "./zh-TW/config.ts";
import { share } from "./zh-TW/share.ts";
import { manageUsers } from "./zh-TW/manageUsers.ts";
import { keys } from "./zh-TW/keys.ts";
import { logs } from "./zh-TW/logs.ts";
import { activity } from "./zh-TW/activity.ts";
import { mcp } from "./zh-TW/mcp.ts";
import { sheet } from "./zh-TW/sheet.ts";
import { apps } from "./zh-TW/apps.ts";
import { security } from "./zh-TW/security.ts";
import { stepUp } from "./zh-TW/stepUp.ts";
import { webhooks } from "./zh-TW/webhooks.ts";
import { settings } from "./zh-TW/settings.ts";
import { siteSettings } from "./zh-TW/siteSettings.ts";
import { regDomains } from "./zh-TW/regDomains.ts";
import { refusedNames } from "./zh-TW/refusedNames.ts";
import { ui } from "./zh-TW/ui.ts";
import { network } from "./zh-TW/network.ts";
import { lanAuth } from "./zh-TW/lanAuth.ts";
import { lanLogin } from "./zh-TW/lanLogin.ts";
import { join } from "./zh-TW/join.ts";
import { notify } from "./zh-TW/notify.ts";
import { commands } from "./zh-TW/commands.ts";
import { toolbox } from "./zh-TW/toolbox.ts";
import { detach } from "./zh-TW/detach.ts";
import { shellHistory } from "./zh-TW/shellHistory.ts";
import { signinLook } from "./zh-TW/signinLook.ts";
import { groups } from "./zh-TW/groups.ts";
import { deviceFacts } from "./zh-TW/deviceFacts.ts";
import { deviceInstall } from "./zh-TW/deviceInstall.ts";
import { access } from "./zh-TW/access.ts";
import { roles } from "./zh-TW/roles.ts";
import { adminGroups } from "./zh-TW/adminGroups.ts";
import { impact } from "./zh-TW/impact.ts";
import { sso } from "./zh-TW/sso.ts";
import { scim } from "./zh-TW/scim.ts";
import { personalGroups } from "./zh-TW/personalGroups.ts";
import { peopleGroups } from "./zh-TW/peopleGroups.ts";
import { tokens } from "./zh-TW/tokens.ts";
import { machineTokens } from "./zh-TW/machineTokens.ts";
import { apiPage } from "./zh-TW/apiPage.ts";
import { proxy } from "./zh-TW/proxy.ts";
import { cliSignIns } from "./zh-TW/cliSignIns.ts";
import { eggs } from "./zh-TW/eggs.ts";
import { notFound } from "./zh-TW/notFound.ts";
import { about } from "./zh-TW/about.ts";
import { cli } from "./zh-TW/cli.ts";
import { fwdKinds } from "./zh-TW/fwdKinds.ts";
import { tunnelName } from "./zh-TW/tunnelName.ts";
import { accountName } from "./zh-TW/accountName.ts";
import { notifyPrefs } from "./zh-TW/notifyPrefs.ts";
import { health } from "./zh-TW/health.ts";
import { settingsEnv } from "./zh-TW/settingsEnv.ts";
import { sshHostGate } from "./zh-TW/sshHostGate.ts";
import { sshHost } from "./zh-TW/sshHost.ts";
import { proxyUrl } from "./zh-TW/proxyUrl.ts";
import { addrOpt } from "./zh-TW/addrOpt.ts";
import { tidy } from "./zh-TW/tidy.ts";
import { carriers } from "./zh-TW/carriers.ts";
import { datasets } from "./zh-TW/datasets.ts";
import { reach } from "./zh-TW/reach.ts";
import { wayIn } from "./zh-TW/wayIn.ts";
import { tunnelPage } from "./zh-TW/tunnelPage.ts";
import { app } from "./zh-TW/app.ts";
import { appName } from "./zh-TW/appName.ts";
import { push } from "./zh-TW/push.ts";
import { members } from "./zh-TW/members.ts";
import { password } from "./zh-TW/password.ts";
import { createUser } from "./zh-TW/createUser.ts";
import { signUp } from "./zh-TW/signUp.ts";
import { registrations } from "./zh-TW/registrations.ts";

export const zhTW: Record<TranslationKey, string> = {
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
};
