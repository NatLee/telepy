/** `appName.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const appName = {
    "appName.title": "App name",
    "appName.description": "What Telepy is called once installed, on the home screen, dock or taskbar, and the title of its notifications. Choose the domain or your own name when people use more than one Telepy server.",
    "appName.mode.telepy": "Telepy",
    "appName.mode.domain": "Domain",
    "appName.mode.custom": "Your own name",
    "appName.domainHint": "Uses {host}, this site's address.",
    "appName.customLabel": "Name",
    "appName.customPlaceholder": "e.g. Lab servers",
    "appName.longHint": "Home screens often show only the first {n} characters.",
    "appName.problem.tooLong": "Keep it to {max} characters or fewer.",
    "appName.problem.control": "Use plain text.",
    "appName.problem.empty": "Type a name and save, or choose Telepy or the domain.",
    "appName.previewHome": "Home screen",
    "appName.previewNotify": "Notification",
    "appName.note": "Everyone can see this name, signed in or not. Installed apps pick a new name up when the browser next checks (Chrome about once a day); on iPhone and iPad, add it to the Home Screen again.",
} as const;
