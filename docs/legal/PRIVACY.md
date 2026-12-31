# Privacy Policy

Effective date: 30 July 2026

Last updated: 25 December 2026

This Privacy Policy explains what Sheet does with your data. Sheet is operated by Deepanshu Mishra ("we", "us", or "our"). It is a desktop app that runs on your machine, with a website at [https://sheet.dipxsy.app](https://sheet.dipxsy.app) and source code at [https://github.com/DeepanshuMishraa/sheet](https://github.com/DeepanshuMishraa/sheet).

This document is a draft for owner and counsel review. It is not legal advice.

## 1. Who we are

- Product: Sheet
- Operator: Deepanshu Mishra
- Website: [https://sheet.dipxsy.app](https://sheet.dipxsy.app)
- Contact: [hello@dipxsy.app](mailto:hello@dipxsy.app)

## 2. The short version

Sheet has no accounts. Your library is stored on your computer. The optional web editor uses a Cloudflare-hosted relay to send data to paired browsers and to people viewing designs you make public. Cloud storage for browser sync is off by default. We do not sell personal data.

## 3. What stays on your machine

The desktop app stores everything in one SQLite file in your OS app-data directory, next to a local key file used for handoff links. This includes:

- Designs and canvas transactions
- Uploaded assets
- Preferences such as theme, accent, interface size, sound, and shortcuts
- Browser-style local storage used by the app window for UI state

You can back this data up, move it, or delete it by copying or removing that folder. Protect backups: they include your library's web connection key and pairing records.

## 4. The local server and MCP

If you enable **Canvas + Chat**, Sheet checks for supported local agent commands and matching MCP entries. Selecting an agent starts it in your project folder or a temporary folder. Sheet sends your messages, attached content, design name and ID, page ID, and selected layer IDs to that agent. The agent may access project files, store conversation history, or send content to its model provider under its own settings. Sheet keeps its copy of the conversation in memory for the open tab.

The app starts a local server bound to `127.0.0.1`. If you use HTTP agents, paired browsers or public designs, it keeps running after you close the window and starts when you log in, unless you turn off **Settings → Agents → Allow Sheet MCP to run in the background**. It serves the editor, the MCP endpoint, and handoff links. It is not reachable from other machines unless you expose it yourself.

When you point an MCP client (for example Claude or Grok Build) at it, that client can read and change your designs through the tools you allow. The client receives the design context those tools return. What it does with that data is governed by the client's own terms and privacy policy, not ours.

Handoff links package design data and token-scoped asset URLs. They work only while the app is running on your machine and can reach the recipient.

## 5. What we collect

The app has no analytics, no tracking, no crash reporting, and no accounts.

Data can leave your machine when you use these features.

- **The web version.** When you open Pair or make a design public, Sheet connects to `web.usesheet.xyz` (`web.sheet.dipxsy.app` in version 1.7.2 and earlier). It reconnects on launch, and stays connected in the background after you close Sheet, for paired browsers, public designs and to collect outstanding cloud edits. Cloudflare terminates secure connections and processes traffic including device credentials, pairing codes, browser credentials, designs, edits and images. The relay uses an IP-based rate limit and keeps a temporary pairing route (code digest to library identifier) for up to 10 minutes. It does not persist design contents for relay-only browsers or public links.

  A paired browser has access to your whole library: every design with its hidden layers, components, comments, pictures and export settings, and for Git projects the current branch, change status and each design’s commit history (short IDs, subjects, author names and dates). It can change and delete designs.

  Sheet stores each paired browser's name, pairing time, cloud sync choice and a hash of its credential in your library. The browser keeps the credential, expiry and settings in its own storage, together with copies of the library list, thumbnails, designs and pictures so it can open them quickly. Sheet tries to remove those copies when the browser signs out, pairs again or learns its access has ended. If removal fails, copies may remain on the device until you clear this site’s data in your browser. Access expires seven days after pairing. Clearing site data signs out that browser but does not revoke a copied credential.

  **Cloud sync for this code** lets Cloudflare store a browser ID, credential hash and expiry, the library list, interface language and accent, and copies of all active designs (including hidden layers, comments, assets, pictures and thumbnails) in a Durable Object for that library. Sheet sends these copies even if the browser isn't open. They are shared by cloud-enabled browsers paired to the same library and expire with the session that cached them unless refreshed by another such browser. They are not end-to-end encrypted.

  While the desktop is unavailable, Cloudflare keeps edits and their attachments for delivery or recovery for up to 30 days from acceptance. Successful deliveries can remain alongside the last snapshot until it is refreshed or expires. Session expiry stops browser access but does not cancel delivery. **Log out** in the browser ends its cloud access as soon as the relay receives the request, and says so when it can't be confirmed. If you then log out only in that browser, a copied credential keeps working until the session expires or you remove the browser. Logging out does not cancel edits the relay already accepted.

  Any cloud-enabled browser paired to the same library can download rejected edits and attachments from **… → Recover edits** on the web home screen. Recovery files include edits to deleted designs. The relay checks which edits are still available when you request each file. A file already downloading can finish after an edit expires. Logging out, deleting a design or downloading a copy does not reset the original 30-day deadline. Downloaded files remain on your device until you delete them.

  **Remove** revokes the browser locally and tells the relay to revoke access and discard its queued edits on the next connection. If the desktop cannot reach Cloudflare, cloud access may continue until the relay receives the change or the session expires. Removing the last cloud-enabled browser also clears the cached copies once the relay receives the change.

  Designs are private by default. Marking a design public lets anyone with its link receive design data, styles and referenced images without pairing. The link contains a stable library identifier and design ID. Making the design private ends public access, but does not remove copies already saved by a viewer.
- **Update checks.** The app asks GitHub for the latest release metadata at `github.com/DeepanshuMishraa/sheet/releases`. GitHub sees your IP address and user agent as in any web request, under [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **Email you send us.** If you write to [hello@dipxsy.app](mailto:hello@dipxsy.app), we keep the message and your address to reply and handle your request.

The marketing website is a static site. It sets no cookies and runs no analytics scripts. Its host, Cloudflare, may log standard request data such as IP address under its own policy.

## 6. Third parties

| Provider | Why | Data involved |
| --- | --- | --- |
| GitHub | Hosts releases and the update manifest | IP address, user agent |
| Cloudflare | Hosts the website, web editor, relay and opt-in browser sync | Standard request data, web traffic and, if enabled, the temporary data described above |
| MCP clients you choose | Work on your designs | Design context you allow |
| Chat agents you choose | Respond to prompts and use tools | Prompts, attachments, design and selection context |

We do not use payment processors, advertising networks, or data brokers.

## 7. Retention

We hold no copy of your designs, so there is nothing for us to retain or delete. Delete the app-data folder to remove your local data. Emails to us are kept as long as needed to deal with your request.

## 8. Your rights

We are based in India and handle personal data in line with the Digital Personal Data Protection Act, 2023. You may ask to access, correct, or erase personal data we hold, and to have a grievance addressed. If you are in the EEA, UK, or Switzerland, you may also object to or restrict processing and port your data. Because we hold almost none, the only data we can find is email correspondence. Write to [hello@dipxsy.app](mailto:hello@dipxsy.app) and we will reply within a reasonable time. You may also complain to the Data Protection Board of India or your local data protection authority.

## 9. Security

The local server binds to loopback only and checks host, origin, and a bridge cookie, so only the app window can use it. Anyone with access to your user account on your computer can read the SQLite file, so protect your device with disk encryption and a login password. No software is completely secure.

## 10. Children

Sheet is not directed to children under 16, and we do not knowingly collect data from them.

## 11. Changes

We may update this policy. Changes are posted here with a new date. The source history is public in the repository.

## 12. Contact

Privacy requests: [hello@dipxsy.app](mailto:hello@dipxsy.app)
