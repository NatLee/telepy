/**
 * 日本語辞書。key は locales/en.ts に準拠;不足するとコンパイルエラー。
 * Japanese dictionary. Keys mirror locales/en.ts; missing keys fail to compile.
 *
 * 一個 namespace 一個檔,在這個語言的目錄裡;這裡只把它們合起來。
 * One file per namespace, in this language's directory; this file only puts them together.
 */
import type { TranslationKey } from "./en.ts";
import { common } from "./ja/common.ts";
import { api } from "./ja/api.ts";
import { nav } from "./ja/nav.ts";
import { admin } from "./ja/admin.ts";
import { language } from "./ja/language.ts";
import { auth } from "./ja/auth.ts";
import { discreet } from "./ja/discreet.ts";
import { tapiLook } from "./ja/tapiLook.ts";
import { login } from "./ja/login.ts";
import { oauth } from "./ja/oauth.ts";
import { firstLogin } from "./ja/firstLogin.ts";
import { tunnels } from "./ja/tunnels.ts";
import { deleteTunnel } from "./ja/deleteTunnel.ts";
import { steps } from "./ja/steps.ts";
import { geo } from "./ja/geo.ts";
import { clientIp } from "./ja/clientIp.ts";
import { sessions } from "./ja/sessions.ts";
import { waits } from "./ja/waits.ts";
import { watch } from "./ja/watch.ts";
import { recordings } from "./ja/recordings.ts";
import { platforms } from "./ja/platforms.ts";
import { tunnelActions } from "./ja/tunnelActions.ts";
import { tunnelDetails } from "./ja/tunnelDetails.ts";
import { hostKey } from "./ja/hostKey.ts";
import { wizard } from "./ja/wizard.ts";
import { terminal } from "./ja/terminal.ts";
import { flow } from "./ja/flow.ts";
import { connect } from "./ja/connect.ts";
import { latency } from "./ja/latency.ts";
import { kbd } from "./ja/kbd.ts";
import { files } from "./ja/files.ts";
import { lanFiles } from "./ja/lanFiles.ts";
import { browser } from "./ja/browser.ts";
import { desktop } from "./ja/desktop.ts";
import { remoteView } from "./ja/remoteView.ts";
import { prefs } from "./ja/prefs.ts";
import { vault } from "./ja/vault.ts";
import { scripts } from "./ja/scripts.ts";
import { config } from "./ja/config.ts";
import { share } from "./ja/share.ts";
import { manageUsers } from "./ja/manageUsers.ts";
import { keys } from "./ja/keys.ts";
import { logs } from "./ja/logs.ts";
import { activity } from "./ja/activity.ts";
import { mcp } from "./ja/mcp.ts";
import { sheet } from "./ja/sheet.ts";
import { apps } from "./ja/apps.ts";
import { security } from "./ja/security.ts";
import { stepUp } from "./ja/stepUp.ts";
import { webhooks } from "./ja/webhooks.ts";
import { settings } from "./ja/settings.ts";
import { siteSettings } from "./ja/siteSettings.ts";
import { regDomains } from "./ja/regDomains.ts";
import { refusedNames } from "./ja/refusedNames.ts";
import { ui } from "./ja/ui.ts";
import { network } from "./ja/network.ts";
import { lanAuth } from "./ja/lanAuth.ts";
import { lanLogin } from "./ja/lanLogin.ts";
import { join } from "./ja/join.ts";
import { notify } from "./ja/notify.ts";
import { commands } from "./ja/commands.ts";
import { toolbox } from "./ja/toolbox.ts";
import { detach } from "./ja/detach.ts";
import { shellHistory } from "./ja/shellHistory.ts";
import { signinLook } from "./ja/signinLook.ts";
import { groups } from "./ja/groups.ts";
import { deviceFacts } from "./ja/deviceFacts.ts";
import { deviceInstall } from "./ja/deviceInstall.ts";
import { access } from "./ja/access.ts";
import { roles } from "./ja/roles.ts";
import { adminGroups } from "./ja/adminGroups.ts";
import { impact } from "./ja/impact.ts";
import { sso } from "./ja/sso.ts";
import { scim } from "./ja/scim.ts";
import { personalGroups } from "./ja/personalGroups.ts";
import { peopleGroups } from "./ja/peopleGroups.ts";
import { tokens } from "./ja/tokens.ts";
import { machineTokens } from "./ja/machineTokens.ts";
import { apiPage } from "./ja/apiPage.ts";
import { proxy } from "./ja/proxy.ts";
import { cliSignIns } from "./ja/cliSignIns.ts";
import { eggs } from "./ja/eggs.ts";
import { notFound } from "./ja/notFound.ts";
import { about } from "./ja/about.ts";
import { cli } from "./ja/cli.ts";
import { fwdKinds } from "./ja/fwdKinds.ts";
import { tunnelName } from "./ja/tunnelName.ts";
import { accountName } from "./ja/accountName.ts";
import { notifyPrefs } from "./ja/notifyPrefs.ts";
import { health } from "./ja/health.ts";
import { settingsEnv } from "./ja/settingsEnv.ts";
import { sshHostGate } from "./ja/sshHostGate.ts";
import { sshHost } from "./ja/sshHost.ts";
import { proxyUrl } from "./ja/proxyUrl.ts";
import { addrOpt } from "./ja/addrOpt.ts";
import { tidy } from "./ja/tidy.ts";
import { carriers } from "./ja/carriers.ts";
import { datasets } from "./ja/datasets.ts";
import { reach } from "./ja/reach.ts";
import { wayIn } from "./ja/wayIn.ts";
import { tunnelPage } from "./ja/tunnelPage.ts";
import { app } from "./ja/app.ts";
import { appName } from "./ja/appName.ts";
import { push } from "./ja/push.ts";
import { members } from "./ja/members.ts";
import { password } from "./ja/password.ts";
import { createUser } from "./ja/createUser.ts";
import { signUp } from "./ja/signUp.ts";
import { registrations } from "./ja/registrations.ts";

export const ja: Record<TranslationKey, string> = {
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
