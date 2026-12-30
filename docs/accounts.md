# Accounts and passwords

<p align="center"><b>English</b> | <a href="./accounts.zh-TW.md">繁體中文</a> | <a href="./accounts.ja.md">日本語</a></p>

Administrators look after accounts under **Users & access → Users**. Everyone looks after their own sign-in under **Preferences → Security**.

Telepy doesn't send email. When someone needs a link to set up their account or to get back in, Telepy shows it to the administrator, who passes it on through whatever already works: a chat message, a phone call, or a walk over to their desk.

This page covers accounts and their passwords: adding someone new, letting people sign up themselves, changing your own password, setting a first one on an account that has none, adding two-step sign-in, and getting someone back in when they can't sign in.

## Creating accounts

Administrators add people under **Users & access → Users** with **New user**. It works whether registration is open or closed, so a server that doesn't let strangers sign up can still take on a new colleague.

![The New user dialog: account name, email, how they sign in the first time, roles and groups](images/en/accounts-new-user.png)

The dialog asks for:

- **Account name**: what they sign in with. Letters (in any script), digits and `. @ + - _`, at most 150 characters, with no `-` at either end. The dialog explains the rule only once you type something it can't take.
- **Email**: optional, unless they'll sign in with Google.
- **First sign-in**: how they get in the first time, described below.
- **Administrator**: for someone who should manage site settings, users and every tunnel.
- **Roles and groups**: where they start. **Roles** are feature permissions: which tools they may use. **Groups** are tunnel sharing: every tunnel shared with a group is theirs from the first sign-in. Both are optional, and both can be changed later on the **Roles & groups** tab under **Manage**.

If you have two-step sign-in, Telepy asks for your passkey or code before it creates the account. A group that has a tunnel marked **Confirm first** makes that confirmation a must: without two-step sign-in, you set it up right there or leave that group out.

### How they sign in the first time

Every new account starts with exactly one way in:

| First sign-in | What happens | Good for |
| --- | --- | --- |
| **Setup link** (the default) | Telepy shows a one-time link that works for 1 hour, 24 hours, 3 days or 7 days. They open it, choose a password and sign in. | Most people. You never learn their password. |
| **Google** | The account waits for their first Google sign-in with the address you entered, and is linked to it then. | Teams that already sign in with Google, on a domain this server accepts. |
| **Temporary password** | You choose one, or press **Generate**, and hand it over. At the first sign-in they must replace it with their own. | A link that's awkward to pass on, for example over the phone, where nobody enjoys spelling out 43 random characters. |

After **Create user**, the dialog shows the link (this once only), the Google address the account is waiting for, or the temporary password to hand over. Telepy emails none of them. Lost a link before it was used? Open **Manage → Security** and create a new one; the old one stops working.

When they open a setup link, the page says **Set up your account** instead of talking about a reset, and the password follows the usual three rules (see [Changing your password](#changing-your-password)).

Until the first sign-in, the user list shows **Waiting for Google sign-in** or **Setup link sent** under the account's status.

### Google invites

An account made with **Google** waits for one particular Google account:

- **The exact verified address.** Only a Google sign-in whose verified email is exactly the one you typed (capital letters aside) links the account. Someone else on the same domain doesn't, and neither does an address that only shares the part before the `@`.
- **The domain must be on the allow-list.** Google sign-ins are accepted only from the domains under **Site settings → Registration & keys**, and the dialog refuses an address outside them. Add the domain there first.
- **Google sign-in must be set up.** Without a **Google client ID** under **Site settings → Server**, the dialog says so and leaves you the other two ways.
- **One waiting account per address.** While an account waits for an address, a second one for the same address is refused.
- **Linked on that first sign-in.** From then on it's an ordinary Google account, and the Audit log has a **Google linked** entry.

Until then nobody can sign in to the account at all, because it has no password. They can add one later on their Security tab, as in [Setting a first password](#setting-a-first-password).

### From the server

On a fresh server, or when nobody can sign in to the web app, the server can create the account:

```bash
docker compose exec backend telepy-server create-user alice --email alice@example.com [--admin] [--google] [--expires 24h]
```

- Without `--google`, it prints a setup link that works for 3 days, or for as long as `--expires` says (`1h` to `7d`).
- `--google` waits for alice's first Google sign-in with the `--email` address instead, under the same rules as the dialog.
- `--admin` makes the account an administrator.

Roles and groups are set in the web app afterwards. Without `PUBLIC_URL`, the link is printed without Telepy's address in front, as with `reset-password` below.

## Signing up

People can also ask for an account themselves. Whether they may is one choice under **Site settings → Registration & keys → Registration**:

| Registration | What happens |
| --- | --- |
| **Closed** | Nobody signs up. The sign-in page has no **Create an account** link, and a first Google sign-in doesn't create an account. Administrators still create accounts as above. |
| **Requires approval** | People sign up, but the account can't be used until an administrator approves it. |
| **Open** | The account works as soon as it's made. It starts without roles or groups. |

A new server starts with **Requires approval**. A server whose registration was already open before the upgrade stays **Open**, so upgrading changes nothing for it. The very first account on a fresh server is always made directly, since somebody has to be the administrator.

Google sign-in follows the same choice. A first Google sign-in from an allowed domain is turned away while registration is closed, creates an account straight away while it's open, and with approval files a request like the sign-up page does; the person is told their account is waiting. Single sign-on providers aren't affected: each has its own **Create an account on first sign-in** switch (see [**Single sign-on**](./sso.md)).

### The sign-up page

While registration is open or requires approval, the sign-in page shows **Create an account** under the form, in every sign-in look. The sign-up page asks for:

![The sign-up page while registration requires approval](images/en/accounts-signup.png)

- **Username**: the same rules as an account an administrator makes (letters, digits and `. @ + - _`, at most 150 characters). The page explains them only once you type something it can't take.
- **Password**, twice, following the usual three rules (see [Changing your password](#changing-your-password)).
- **Email**: optional. Administrators see it; Telepy doesn't send mail to it.
- **Why do you need an account?**: optional, at most 300 characters, and only asked when an administrator approves sign-ups.

With approval the button is **Send request**, and the page then says an administrator will review it. When registration is open it's **Create account**, followed by **Sign in** with the name already filled in.

One address can sign up at most 5 times an hour, and at most 100 requests can wait at once. Trying names counts too: after 30 tries in an hour, taken or not, that address waits. Past any of these limits the page asks them to try again later; a hundred strangers in the queue is a different conversation anyway.

Telepy doesn't email anyone when a request is decided. Until then, signing in with the right password says the account is waiting for approval; after a decline, it says the sign-up was declined, with the administrator's reason if there is one. A wrong password gets the usual answer, so the sign-in page doesn't tell a stranger which names have a request.

### Approving and declining

Requests wait at the top of **Users & access → Users** under **Waiting for approval**, newest first: the name, password or Google, the email, the note, when they asked and from which address. A request nobody has decided after 90 days stays in the list without its address: Telepy keeps addresses for 90 days, here as in the sign-in history. The sidebar counts them, and every administrator gets a notice when a new one arrives. For a chat channel, subscribe a site webhook to **Sign-up waiting for approval** (see [**Webhooks**](./webhooks.md)).

![Waiting for approval: two requests with their notes, and a declined one folded below](images/en/accounts-queue.png)

- **Approve** offers the same choices as **New user**: **Administrator**, **Roles** and **Groups**. The account can sign in right away. A self-made account never gets roles or groups on its own, only the ones you pick here or later under **Manage**. With two-step sign-in, Telepy asks for your passkey or code first.
- **Decline** takes an optional reason of up to 300 characters, which the person sees when they sign in with the right password.

![Approving a sign-up: Administrator, roles and groups](images/en/accounts-approve.png)

Declined requests fold into one line under the queue that opens to who declined them and when. The account and its request are deleted 7 days after the decision. Until then the account stays disabled and its name stays taken. In the user list, these accounts show **Waiting for approval** or **Declined** instead of a status.

When two administrators decide on the same request, the first one counts. The second is told someone else already did and the list refreshes.

Switching **Account Enabled** on under **Manage** for an account that is waiting, or was declined, accepts the sign-up as well: the request leaves the queue and the account stays. A waiting account is disabled from the moment it is made, so there is no window in which it works before someone has said yes.

## Changing your password

Open **Preferences → Security** and press **Change password**. Type your current password, then the new one twice.

A new password has three rules:

- At least 8 characters (and at most 1024).
- Not your account name. Capital letters don't make it a different word.
- Not the same as the current one.

The strength bar under the field is advice. Only these three rules are enforced.

When you save, every other browser signed in to your account is signed out; the one you're using stays. Turn off **Sign out my other browsers** first if you'd rather keep them. API tokens and `telepy login` sign-ins are not affected.

A wrong current password counts like a wrong password on the sign-in page. Too many in a row from the same address and the form pauses for a while, under the same site settings (**Wrong passwords before a pause**, **Pause after too many wrong passwords**).

## Setting a first password

An account made through Google sign-in, or one that signs in with passkeys only, has no password. Its Security tab shows **Set a password** instead, without a field for the current one.

With no old password to check, Telepy makes sure it's you another way:

- **With two-step sign-in**: you confirm with a passkey or a code, as for other sensitive changes.
- **Without it**: Google confirms that it's you. If you signed in through Google within the last 15 minutes, that counts. Otherwise the window shows Google's button, and the password you typed is saved once Google has confirmed.

That way a browser someone forgot to sign out of isn't enough to add a password and keep a way in.

An account that signs in through single sign-on, or one a provider manages over SCIM, can't get a password this way: its Security tab names the provider instead of offering one. When someone leaves, the identity provider switches their account off. A Telepy password would be a way in that it can't close. While the provider is switched off nobody gets in through it, so [such an account can have a password then](#accounts-a-provider-manages).

## Adding two-step sign-in

Under **Preferences → Security** you can add a second step to your sign-in: a passkey, an authenticator app, or both. From then on Telepy asks for it whichever way you sign in, Google and single sign-on included. Only signing in with the passkey itself is a single step. The first one comes with recovery codes, shown once. Keep them somewhere else than on the phone they are for. Each one works once. When all of them are used, Telepy no longer asks for one, and the Security tab tells you to press **New codes**.

**Before the first one, Telepy asks for your password.** Whoever adds it can answer every "Confirm it's you" from then on, and a browser someone forgot to lock shouldn't be enough for that. Linking [single sign-on](./sso.md#linking-your-existing-account) asks the same way, because it adds a way in.

- **You'd rather not type it, or don't remember it**: if your account is linked to Google or single sign-on, press **Confirm with … instead** under the field and sign in there once. You stay signed in to Telepy and come back to where you were.
- **Your account has no password**: Google or single sign-on confirms it's you in the same way.
- **You signed in with one of them within the last 15 minutes**: that counts already, and nothing is asked. A confirmation counts just as long.
- **None of this works for you**: ask an administrator. They can give you a [reset link](#a-reset-link), unless [a provider manages your account](#accounts-a-provider-manages).

From then on, changes here ask for the second step instead. In the terminal, `telepy mfa totp add` [asks for the password too](./cli.md#your-password-and-two-step-sign-in) when it's the first one.

## When someone can't sign in

Administrators help from **Users & access → Users**: find the person, press **Manage** and open the **Security** tab. Its **Password** section offers two ways back in. A reset link is the usual one; a temporary password is for when the link alone won't do. **How resets work** next to them draws both paths side by side.

Two rules apply to both:

- **Not for your own account.** Change yours on the Security tab like everyone else.
- **Confirm it's you first.** If you have two-step sign-in, Telepy asks for your passkey or code before it changes someone's password.

![Manage → Security: the Password section, with a temporary password that works until a date](images/en/accounts-security.png)

The **i** next to **Password** opens **How resets work**, which draws both ways for this person and marks where they are right now:

![How resets work: the reset link and the temporary password side by side, and which one to use](images/en/accounts-reset-info.png)

### A reset link

1. Press **Create reset link** and choose how long it works: 1 hour, 24 hours, 3 days (the default) or 7 days.
2. Leave **Sign them out everywhere now** on, or turn it off. When it's on, every browser signed in to the account is signed out at once, which is what you want if someone else may know the password.
3. Press **Create link**, copy the link and hand it over. Telepy shows it this once only.

The person opens the link, sees which account it's for, and chooses a new password under the same three rules. They then land on the sign-in page with their account name filled in. Setting the password also signs out any browser still signed in to the account.

Worth knowing:

- **It works once.** A link that was used, has expired or was cancelled says so, and asks the person to get a new one.
- **Two-step sign-in stays.** The link replaces only the password, so whoever opens it still needs the passkey or code to sign in. On such an account, a link posted in the wrong chat isn't enough on its own.
- **One link at a time.** A new link cancels the previous one, and **Cancel link** cancels it without a replacement. Changing the password any other way cancels it too.
- **The secret stays out of logs.** It sits after the `#` in the address, a part browsers never send to a server, so it doesn't end up in server or proxy logs. The page also removes it from the address bar as soon as it opens.
- **Disabled accounts.** A link for a disabled account starts working once the account is enabled again.

### A temporary password

This is for when a link won't get them in: they lost the phone with their authenticator app, and the recovery codes were saved on the same phone.

Press **Set temporary password**, type one or press **Generate**, and confirm. Telepy then:

- sets that password (the same three rules apply);
- removes the account's two-step sign-in: authenticator app, passkeys and recovery codes;
- signs out every browser signed in to the account;
- cancels a reset link that hasn't been used.

The window then shows the password once more, with a copy button, so a generated one isn't lost with the form. Hand it over.

A temporary password works for **7 days**. The window says until when, and so does the account's **Password** line under **Manage → Security**. Left unused past that, it no longer signs in: the person is told it has expired (only after typing it correctly), and you set another one or send a reset link. A password that you know and that probably travelled through a chat shouldn't stay good forever, least of all on an account whose two-step sign-in was just removed.

At the next sign-in the person has to choose their own password and, if they had two-step sign-in, set it up again before anything else in Telepy works.

API tokens and CLI sign-ins are not deleted. They are refused until the person has finished those steps, and then work as before. If you're doing this because the account may be in someone else's hands, revoke them as well on the **API & CLI** tab of the same window.

### Which one to use

| Situation | Use |
| --- | --- |
| Forgot the password, still has their passkey or authenticator app | A reset link |
| Someone else may know the password | A reset link, with **Sign them out everywhere now** on |
| Lost the phone, passkeys or recovery codes, so two-step sign-in won't let them in | A temporary password |
| Someone else may have added their own passkey or authenticator to the account | A temporary password, then revoke tokens on the **API & CLI** tab |

## Every account keeps a way in

Telepy won't leave an account with no way to sign in. A way in is a password, a passkey, Google sign-in (while this server has it set up) or a single sign-on provider that is switched on. An authenticator app and recovery codes don't count: they are the second step, not the way in.

- **Your last passkey** can't be removed on the Security tab while it's the only way you sign in. Set a password or add another passkey first.
- **Reset two-step verification** in the Manage dialog is refused when passkeys are the person's only way in, because it would clear them all. **Set temporary password** does the same job and leaves a password behind.
- **Unlinking single sign-on** is refused when it's your last way in. Add a passkey or link another provider first.
- **Switching a provider off** asks once more and names the accounts that sign in only through it. It's allowed, for the day the provider itself is in trouble, but those people can't sign in until it's back on, or until you give them a reset link or a temporary password. The Audit log says who they were.
- **Deleting a single sign-on provider** is refused while active accounts sign in only through it. The dialog names them. Switch the provider off, give each of them a temporary password or a reset link (a link counts once it has been used), or disable those accounts, then delete it.

Disabled accounts don't count: they aren't supposed to get in anyway.

## Accounts a provider manages

While a provider is switched on, some passwords aren't Telepy's to hand out:

- An account the provider manages over **SCIM**. The provider decides who gets in.
- An account that signs in through **single sign-on** and has no Telepy password.

For these, the Manage window names the provider and offers neither a reset link nor a temporary password, and the server command below refuses too. Help the person at the identity provider instead. [**Single sign-on**](./sso.md#accounts-made-by-the-provider-scim) explains how SCIM accounts work.

**While the provider is switched off**, nobody can sign in through it, so these accounts are like any other: a reset link, a temporary password and the server command all work. Someone who is still signed in can also set a first password themselves, once it's certain that it's them: with their two-step sign-in, or because they signed in through the provider within the last 15 minutes. After that nothing can confirm it, so send them a reset link.

When the provider is back on, a password given in the meantime keeps working, and a temporary password nobody has replaced yet can be given again. A reset link that hasn't been used yet stops working until the provider is off again; the Manage window still shows it, with **Cancel link** beside it.

An account linked to single sign-on that also has its own Telepy password isn't affected: its password can be reset like any other. People link and unlink providers themselves, as described in [**Linking your existing account**](./sso.md#linking-your-existing-account).

## When no administrator can sign in

If the administrators themselves are locked out, the server can print a reset link:

```bash
docker compose exec backend telepy-server reset-password <username>
```

The link works for 3 days, and every browser signed in to the account is signed out. The options:

- `--expires 24h`: how long the link works, from `1h` to `7d`.
- `--keep-sign-ins`: leave the account's browsers signed in.
- `--temporary`: set a temporary password instead of printing a link. It does what the button does: two-step sign-in removed, every browser signed out. The password is read from `TELEPY_TEMPORARY_PASSWORD`, or else from the first line of standard input.

For example:

```bash
# A link that works for 24 hours
docker compose exec backend telepy-server reset-password alice --expires 24h

# A temporary password, typed without showing it on screen
read -rs PW
printf '%s\n' "$PW" | docker compose exec -T backend telepy-server reset-password alice --temporary
```

Without `PUBLIC_URL`, the command prints only the end of the link (`/account-setup#…`); put Telepy's web address in front of it. The command needs no sign-in, only access to the server, so anyone who can run commands there can let themselves into any account. Keep that list short.

## What is recorded

Every change to an account, or to a way into one, appears in the admin **Audit log**:

| Event | When |
| --- | --- |
| **Account created** | An administrator or `telepy-server create-user` made an account, with how it signs in first and its roles and groups; or someone signed up by themselves |
| **Sign-up** | Someone asked for an account (with a password or Google) while sign-ups need approval, and an administrator approved it (with its roles and groups) or declined it (with the reason); 7 days later Telepy deleted the declined account |
| **Administrator role** | An administrator gave it to someone, or took it away |
| **Account disabled**, **Account enabled** | By whom, and how many browsers disabling signed out. Each session that was open has an entry of its own |
| **Password changed** | Someone changed their password or set a first one, with how many other browsers were signed out |
| **Password reset link** | A link was created (by whom, for how long), cancelled, or used |
| **Temporary password** | An administrator set one, and whether two-step sign-in was removed |
| **Two-step verification** | Someone turned their authenticator app on or off, added, renamed or removed a passkey, or made new recovery codes |
| **Two-step verification reset** | An administrator took someone's second step away, and which ones that were |
| **Signed out by an admin** | An administrator signed someone out: which browser, or how many |
| **Sign-in token used again** | A sign-in token was used again after the browser had been given a new one, so somebody may hold a copy (the browser itself repeating a request right away doesn't count). Telepy signed that browser out; the entry says which one it was and where the token was used |
| **Personal SSH key** | Someone added or removed a key of their own, with its name and fingerprint, or changed one, with what changed |
| **API token**, **Connected app**, **CLI sign-in** | A token was made, an app connected or `telepy login` used, with what it may do; and how that ended |
| **Google linked** | An account made for Google signed in with Google for the first time |

An entry says who did it and, when it wasn't the website, by what: `bob via API token "ci"`. Pressing Save without changing anything leaves no entry. When the server command did it, the entry names `telepy-server (command line)` instead of an administrator. Passwords, codes, links, keys and tokens are never written down, only that they changed. A temporary password for an account that was already there also leaves a warning in the backend's log.

What is changed for the whole site is in the same place: **Site settings** (each setting, what it was and what it is; a web address only up to its host, because the rest may hold a key), roles and groups, feature access, sign-in providers, site-wide webhooks, command rules and commands. Signing in isn't: each account has its own sign-in history for that.

Not every entry has a person behind it. What a sign-in provider changed starts with `company directory sync ("Corp")` or names the provider at the end ([examples](./sso.md#what-the-audit-log-says)). What Telepy did by itself starts with `Telepy itself`: it deleted a declined sign-up, say, or paused a site-wide webhook that kept failing.
