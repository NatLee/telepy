# Single sign-on (OIDC)

<p align="center"><b>English</b> | <a href="./sso.zh-TW.md">繁體中文</a> | <a href="./sso.ja.md">日本語</a></p>

Telepy can let people sign in with your organization's identity provider instead of a Telepy password. Okta, Microsoft Entra ID, Google Workspace, Keycloak, Authentik, Dex, and any other OpenID Connect provider that supports the authorization code flow with PKCE all work. Each provider you add gets its own button on the sign-in page: "Continue with Okta", and so on.

The password still works. So do passkeys, Google sign-in and Telepy's own two-step sign-in. Single sign-on is one more way in, not a replacement for the others, and nobody is forced to use it.

## What you need

- An administrator account on Telepy.
- Permission to register an application at your identity provider.
- `PUBLIC_URL` set to Telepy's address, for example `https://telepy.example.com` (Site settings → Server, or `.env`). Without it the callback address follows whatever address you happen to be browsing on, and your provider will refuse it the day that changes.

## Setting up a provider

### At the provider

1. Register a new **web application**. Some providers call it an OIDC client, an app registration, or a confidential client.
2. As the redirect URI, enter the callback address Telepy shows for this provider. It looks like `https://telepy.example.com/api/auth/oidc/okta/callback`, and the last part before `/callback` is the provider's slug in Telepy.
3. Allow the scopes `openid`, `email` and `profile`.
4. Copy the issuer URL, the client ID and the client secret.

A public client without a secret works too. Telepy then relies on PKCE alone, which providers accept but security reviewers enjoy discussing.

### In Telepy

1. Open **Site settings → Sign-in → Single sign-on (OIDC)** and choose **Add provider**.
2. Give it the name people will see on the button.
3. Paste the issuer URL and press **Check**. Telepy reads the provider's discovery document and its signing keys, and tells you what it found or why it can't use the address.
4. Register the callback address shown in the dialog at the provider, if you haven't already.
5. Fill in the client ID and secret, decide the account rules (next section), and save.
6. Press **Test sign-in**. You sign in at the provider once, and Telepy shows the claims it received and what it would do with them: which account it would sign in to, create, or refuse. Nobody is signed in or created by a test.
7. When the test looks right, switch the provider on. Its button appears on the sign-in page.

Tip: save a new provider switched off, test it, then switch it on. Tests work on providers that are switched off.

A provider that active accounts sign in through and nothing else can't be deleted until they have another way in (or are disabled), and switching it off asks once more. See [Every account keeps a way in](./accounts.md#every-account-keeps-a-way-in).

### Notes per provider

| Provider | Issuer URL | Worth knowing |
| --- | --- | --- |
| Okta | `https://<your-org>.okta.com` or `https://<your-org>.okta.com/oauth2/default` | Use the same one the app's sign-in policy belongs to |
| Microsoft Entra ID | `https://login.microsoftonline.com/<tenant id>/v2.0` | `email` is often missing; choose **preferred_username** for usernames. Entra doesn't send `email_verified`, so linking by email never applies and **Allowed email domains** must stay empty (limit by tenant or groups) |
| Google Workspace | `https://accounts.google.com` | Google lets in *every* Google account. Always fill in **Allowed email domains** |
| Keycloak | `https://<host>/realms/<realm>` | |
| Authentik | `https://<host>/application/o/<app slug>/` | Keep the trailing slash exactly as Authentik shows it |
| Dex | The `issuer` from Dex's config | |

## Who gets in

When someone signs in with a provider, Telepy decides the account in this order:

1. **Linked before**: the same Telepy account as last time. Telepy finds it by the provider's stable user ID (`sub`), not by the email, which can change.
2. **Link by verified email** (off by default): an existing account with the same email, but only when the provider says the email is verified. Turn this on only for a provider your organization runs. Whoever controls an email address there gets the Telepy account with that address, administrators included.
3. **Create an account on first sign-in** (on by default): a new account named after the part of the email before the `@`, or after `preferred_username`. If that name is already taken, Telepy refuses rather than guess, and says so.
4. Otherwise nobody gets in. People link their existing account themselves (next section).

**Allowed email domains** (empty by default) applies to every sign-in through that provider, existing accounts included. Leave it empty when the provider only lets your own people in; fill it in when it lets in the whole world (Google). The email only counts when the provider marks it verified (`email_verified`): an unverified address is whatever the person typed, so its domain proves nothing. A provider that never sends the mark (Microsoft Entra ID) can't use this list; with a multi-tenant Entra app, use the tenant's own issuer or **Only these groups may sign in** instead.

A provider's "create an account" switch does not depend on the **Registration** setting under **Site settings → Registration & keys** (closed, requires approval or open), which covers password sign-ups and Google sign-in. Accounts a provider creates don't wait for approval.

After the account is decided, the usual rules apply: a disabled account stays out, and an account with two-step sign-in is still asked for its passkey or code. Your provider's own MFA happens before that, at the provider. Yes, that can mean two MFA prompts; Telepy would rather ask twice than not at all.

## Groups and roles

Your provider already knows who is in which team. Telepy can use that, under **Groups and roles** in the provider's settings:

- **Only these groups may sign in**: people outside every listed group are turned away at this provider's button, and can't link their account to it either. Empty = anyone the provider lets in.
- **Provider group → Telepy**: a provider group can make someone an **administrator**, give them a Telepy **role**, or put them in a Telepy **group**. The two are kept apart on purpose:
  - A **role** (Users & access → Roles) carries feature rules: who may use the terminal, files, the remote desktop and so on. A role never appears in share dialogs and never gives anyone a tunnel.
  - A **group** (Users & access → Groups) is for sharing: tunnel owners see it in their share dialog, and every member gets the tunnels shared with it. A group never turns a feature on or off.

  Several rules may point at the same role or group; a person gets everything the groups they are in call for.

The rules are applied every time someone signs in with that provider, and they follow a few rules of their own:

- Group names are matched exactly, capital letters included.
- Telepy only takes away what **this provider gave**. A membership or an admin right an administrator gave by hand stays, even when the person leaves the matching group at the provider.
- If the ID token carries no groups claim at all, it depends on the person. When the provider has given them something before, the claim is clearly set up, so its absence means they are in no group now (Keycloak and Entra ID leave the claim out when a person has no groups) and what the provider gave is taken away. When it never gave them anything, nothing changes: Telepy can't tell "in no group" from "not set up to send groups", and would rather not guess. An empty list always means "in no group".
- The last active administrator is never demoted, so the site can't end up with nobody in charge.
- The person's own Telepy two-step sign-in still runs after the roles are applied.

On Roles, Groups and Feature permissions, members and administrators that came from a provider are marked with a building icon. Removing one there lasts only until their next sign-in, so change the group at the provider instead. **Test sign-in** shows the groups the provider sent and what would change, before anything does.

### Sending groups from each provider

| Provider | Groups claim | What to set up |
| --- | --- | --- |
| Okta | `groups` | Add a groups claim to the app (or the authorization server) with a filter such as "starts with telepy-" |
| Microsoft Entra ID | `groups` or `roles` | `groups` sends object IDs, not names; app roles (`roles`) are usually easier to read |
| Google Workspace | | Google's ID token has no groups; use allowed email domains instead |
| Keycloak | `groups` or `realm_access.roles` | Add a Group Membership mapper (claim name `groups`, full path off), or use realm roles |
| Authentik | `groups` | Sent with the `profile` scope |
| Dex | `groups` | Add `groups` to the scopes |

## Sharing tunnels with a group

Groups can also open tunnels. On a tunnel's share dialog, the **Groups** tab shares it with a group, with a permission, the accounts members may log in as, and an optional end date, just like sharing with a person. Everyone in the group then has the tunnel, each with their own share, and that follows the group: people who join it get the tunnel, people who leave it lose it and their open sessions end. Because single sign-on rules and SCIM can keep groups in step with your provider, an identity provider group ends up deciding who reaches which tunnel.

Roles never come into it. A role decides which tools people may use and is never offered in a share dialog, so making a role for contractors without the terminal doesn't put it in front of every tunnel owner. Being in a group, in turn, never changes anyone's features.

There are two kinds of group:

- **Groups admins keep** are made on Users & access → Groups, and their members are kept there by admins, or filled by single sign-on rules or SCIM. Every tunnel owner can share with them, and such a share always counts. Before a member change or a delete, the page lists who would gain a tunnel, who would lose one, and whose permission or accounts on one would change; deleting a group ends every tunnel share with it.
- **Personal groups** are made by anyone who may share tunnels, on the sidebar's **Groups** page or right in the share dialog's **Groups** tab. Only their maker sees them, and they never change what anyone may use. A share with one counts only while its maker's account is enabled and they still own the tunnel, or hold Admin on it through their own share or a group admins keep. Otherwise the share is paused and its members get nothing through it until that changes, so losing Admin really ends what you shared. Anyone can add you to their personal group, so you can always leave one: the **Groups** page lists the groups you are in with **Leave the group**, and so does the tunnel page's **Access** tab. Adding people needs a tunnel you own or administer.

Outside the admin area people never see this split: every group just says who keeps its members — you, someone else, admins, or your company accounts (single sign-on or SCIM).

- **Someone shared with directly keeps their own share.** The group never changes it. **Set this person on their own** turns a share that came through a group into their own.
- **When that share ends, the group applies.** Stopping it, or its end date, takes away their own share, not what the group gives. The share dialog says what will be left, where you set the end date and again before you stop the share, and it asks first when an earlier end date would give them more. When the group gives more than they had, leaving their own share is not a way to get it: whoever manages the tunnel has to end it.
- **Several groups add up.** Someone in two groups the tunnel is shared with gets the higher permission, every account of both, and the later end date.
- **Changes go through the group.** A share that came through a group can't be revoked, changed or left one person at a time: take the person out of the group, or change or stop the group's share. Access requests still work on top of it.
- **Tunnels marked Confirm first ask before anyone gets more.** Sharing one, raising a permission, adding an account, approving a request, or putting people in a group that has the tunnel takes your passkey or code. Taking access away never does. Single sign-on rules and SCIM have nobody to ask, so they go ahead.
- Only the tunnel's owner and its Admins share with groups, as with people. The tunnel's **Logs** have one line for every person a change reached, with who made it and how they were signed in.

## Linking your existing account

Anyone can link their own account in **Preferences → Security → Single sign-on**:

1. Press **Link** next to the provider and confirm it's you: with your passkey or a code if your account has two-step sign-in, otherwise as when [adding the first second step](./accounts.md#adding-two-step-sign-in), usually with your Telepy password. If another single sign-on provider confirmed it, you are back on this page first: press **Link** once more.
2. Sign in at the provider. You come back to a page that says the account is linked. An account the provider's button would turn away, because of its email domain or its groups, can't be linked.

From then on the provider's button signs you in to that account. **Unlink** removes the link; with two-step sign-in, it asks for that first. Telepy won't let you unlink your last way in: keep a password, a passkey, or another link. An account that signs in only through single sign-on [can't set a password here](./accounts.md#setting-a-first-password), so add a passkey or link another provider first.

## The command line

`telepy login` signs in through the browser. When the browser isn't signed in to Telepy yet, its sign-in page shows the same single sign-on buttons, so the CLI works with single sign-on without any extra setup.

## Signing out

By default, signing out of Telepy ends the Telepy sign-in only; the provider keeps its own session, so the next press of its button may go straight through. To end both, switch on **Also sign out at the provider when signing out of Telepy** in the provider's settings and register the **sign-out redirect URI** it shows (`https://<telepy>/login`) at the provider: Okta calls it a sign-out redirect URI, Keycloak a valid post logout redirect URI, Entra a redirect URI of the app.

When someone then presses Sign out, Telepy sends their browser to the provider's sign-out page with that sign-in's ID token as the hint, and the provider sends it back to Telepy's sign-in page. It only happens when the person signs out themselves: being signed out by an administrator, from another device or because the sign-in expired never takes anyone to the provider. A provider without a published sign-out endpoint (Google is one) can only be signed out of Telepy; the **Check** button shows whether yours has one.

## Accounts made by the provider (SCIM)

Without it, single sign-on creates an account the first time someone signs in. With SCIM the provider manages accounts ahead of that: it creates them, keeps names and emails current, switches people off when they leave, and keeps groups in step. Okta and Microsoft Entra ID both speak it.

To turn it on, open the provider in **Site settings → Sign-in → Single sign-on**, go to the **Provisioning (SCIM)** tab and press **Create token**. Copy the token right away: Telepy keeps only its hash and won't show it again. Then give the provider the base URL `https://<telepy>/api/scim/v2` and the token:

| Provider | Where | Base URL goes in | Token goes in |
| --- | --- | --- | --- |
| Okta | Your app → General → Provisioning: SCIM, then Provisioning → Integration | SCIM connector base URL (unique identifier field `userName`; tick push new users, profile updates and groups) | Authentication mode HTTP Header |
| Microsoft Entra ID | Enterprise application → Provisioning → Automatic | Tenant URL | Secret token |

What the provider can do:

- **Create accounts.** The username is the part of `userName` before the `@`, tidied the same way as single sign-on usernames. An account that already exists with that username is never taken over: the provider gets a conflict and you decide what to do.
- **Change accounts.** Name and email follow the provider.
- **Switch accounts off.** `active: false` does what disabling the account here does: web sign-ins and live sessions end, MCP agent sessions close, and the keys Telepy installed leave the devices. Switching it back on restores access. The last active admin is never switched off; the audit log then says the provider asked.
- **Delete accounts.** A delete switches the account off instead of removing it, so recordings, logs and tunnels stay. The last active admin isn't switched off here either; the provider only stops managing that account. If the provider later creates the same person again, they get the same account back.
- **Push groups.** The SCIM tab's **Groups the provider pushes become** decides what each pushed group turns into: a Telepy **role** (feature rules, the default) or a Telepy **group** (tunnel owners can share with it). Pick roles when the provider's groups stand for job functions and groups when they stand for teams. Changing the choice only affects groups pushed afterwards; ones SCIM already made stay what they are. Either way the members are the ones the provider sends, people the provider didn't create are never taken out, a name an existing Telepy role (or group) already has is refused, and a group the provider deletes is deleted here too.

When someone the provider created signs in through single sign-on for the first time, Telepy links that sign-in to their account (the same email, or a `preferred_username` equal to the `userName` the provider sent over SCIM; whole values, so the same name at another domain is someone else), whether or not linking by verified email is on. The email only counts when the provider marks it verified; otherwise anyone at the same provider who changed their email to someone else's would get that account. Microsoft Entra ID never sends that mark, so with Entra take the username from `preferred_username` (the UPN), which still matches.

Only an admin who confirmed it's them can make a token. **Replace token** stops the old one at once; **Turn off** stops provisioning but keeps every account and group it made. The token reaches `/api/scim/v2` and nothing else. The user list marks the accounts a provider manages; a change you make to one of them may be undone by the provider's next sync. What the provider changes is [in the audit log](#what-the-audit-log-says).

## What Telepy checks

- **Each sign-in is bound to the browser that started it.** Telepy gives the browser an HttpOnly cookie at the start. A callback address opened in another browser, for example one someone sends you, signs nobody in.
- **Each provider has its own callback address**, so an answer meant for one provider can't be passed off as another's.
- **The ID token** must be signed with one of the provider's published keys (RSA, ECDSA or EdDSA; unsigned and HMAC tokens are never accepted) and carry the right issuer, audience, expiry and the nonce from this sign-in.
- **Everything is single use.** The state, the code and the ticket the browser gets at the end all work once, within minutes.
- **A provider can also confirm that it's you** before [the first second step](./accounts.md#adding-two-step-sign-in), instead of the Telepy password. Telepy then asks it for a sign-in at most 15 minutes old (`max_age`), and only the account linked to yours counts. A provider that ignores `max_age` may confirm without asking anything.
- The client secret is stored encrypted with `SECRET_KEY` and is never shown again after saving.

## What the audit log says

Every change to a provider and every link or unlink appears in the admin **Audit log**. So does whatever the provider itself changed here, under the provider's name:

| What happened | What the entry says |
| --- | --- |
| Someone signed in, and the groups the provider sent put them in a role or took them out of one | `grace joined the roles "Ops", "Dev" (groups from "Corp")` |
| Those groups made someone an administrator, or ended that | `grace became an administrator (groups from "Corp")` |
| SCIM made or changed an account | `company directory sync ("Corp") changed the account ann: email "ann@old.example" → "ann@corp.example"` |
| SCIM switched an account off or back on | `company directory sync ("Corp") disabled ann: 2 browsers signed out` |
| SCIM made, changed or deleted a role or a group | `company directory sync ("Corp") changed the role "Ops": added ann; removed bob` |

Only what really changed is there: a provider that sends everything again every hour adds nothing. The one exception is a change Telepy didn't make because it would have left the site without an administrator: that is noted once, not at every sync. Sign-ins appear in each person's sign-in history as "Single sign-on".

## When it doesn't work

| What the page says | Usually means |
| --- | --- |
| No Telepy account is linked to this sign-in yet | Creating accounts is off, and this person hasn't linked one. They sign in another way and link it, or you switch account creation on |
| A Telepy account with your username already exists | Someone already has that username. They sign in with it and link the provider |
| Accounts from that email domain can't sign in here | The email isn't in **Allowed email domains** |
| The provider hasn't confirmed your email address, and this server only lets in confirmed addresses from certain email domains | **Allowed email domains** is set and the ID token doesn't say `email_verified: true`. Verify the address at the provider; if the provider never sends that claim, empty the list |
| Finish signing in in the same browser you started in | The cookie was lost: another browser, a private window that closed, or cookies blocked for this site |
| Single sign-on didn't work | Most often the client secret, the redirect URI or the clock. The backend log says which (`[OIDC]` lines) |
| The sign-in provider refused the request | The provider's settings for Telepy: the redirect URI, the allowed scopes, or the app isn't assigned to this person |
| This sign-in option only lets in certain groups, and the provider sent no groups for you | **Only these groups may sign in** is set, but the ID token has no groups claim. Usually the person is in no groups (Keycloak and Entra ID then leave the claim out); otherwise check the claim name or the provider's groups setup |
| Your groups at the provider aren't allowed to sign in here | The person is in none of the listed groups |

For anything else, run **Test sign-in** first. It shows exactly what the provider sent.
