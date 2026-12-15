# Design system

One set of tokens and components styles the desktop app, the web app and the extension popup.

| File | Holds |
| --- | --- |
| `crates/app-ui-kit/assets/tokens.css` | Every color, size, radius, shadow and duration, for light and dark |
| `crates/app-ui-kit/assets/main.css` | The app's components, written only against tokens |
| `extension/src/popup.css` | The popup's components. `build.mjs` copies `tokens.css` beside it |
| `crates/app-ui-kit/src/ui/icons.rs` | `Icon { glyph }`, the stroke icon set |
| `crates/app-ui-kit/src/ui/theme.rs`, `src/state/theme.rs` | `ThemeToggle`, and the stored theme choice |
| `docs/design-system.html` | A gallery of every token and component, rendered from the real stylesheets |

Open `docs/design-system.html` in a browser to see the system. Add `#light` or `#dark` to the URL to pin a theme.

## Rules

1. **Components never name a color.** They read a token. A new theme, or a new brand color, is an edit to `tokens.css` alone.
2. **No webfonts or remote assets.** The app runs air-gapped, so type comes from the system font stack.
3. **Addresses, hashes and encoded payloads are mono.** Similar characters must stay distinguishable.
4. **A QR is dark on white in both themes.** A camera has to read it. `--qr-bg` does not change with the theme.
5. **Color is never the only signal.** Every status chip carries a word.

## Themes

The OS setting applies by default. `<html data-theme="light">` or `data-theme="dark"` pins one. `ThemeToggle` sets that attribute and stores the choice in `localStorage` under `airlock.theme`.

The dark values appear twice in `tokens.css`: once for the OS setting and once for the pinned attribute. Change both together.

## Color

| Role | Tokens | Use |
| --- | --- | --- |
| Surfaces | `--bg`, `--surface`, `--surface-2`, `--surface-3` | Page, card, sunken or hover, pressed |
| Lines | `--border`, `--border-control`, `--border-strong` | Dividers, field and button outlines, hover outlines |
| Text | `--text`, `--text-2`, `--text-3` | Primary, secondary, hints and placeholders |
| Brand | `--brand`, `--brand-hover`, `--brand-active`, `--brand-text`, `--brand-soft`, `--brand-line` | Primary action, selection, focus |
| Status | `--ok-*`, `--warn-*`, `--danger-*`, `--info-*` | Each has `-text`, `-soft`, `-line`, `-solid` |

Status colors have fixed meanings:

- **Green**: verified or local. A valid signature, a local signer, an IDL that matches.
- **Amber**: check this. An imported address, an unknown account, a signature still missing.
- **Red**: wrong or flagged. An invalid signature, a red-flagged token, an IDL that differs.
- **Blue**: a neutral result message.

Brand color never carries a status, so "primary action" and "signed" cannot be confused.

Contrast, checked for both themes: body and secondary text at least 7:1, hint text and all status text at least 4.5:1 on their backgrounds, field outlines and status dots at least 3:1.

## Type, space, shape

- Type scale: 11, 12, 13, 14 (body), 16, 18, 22, 28 px. Weights 400, 500, 600.
- Space: a 4px grid, `--space-1` (4px) to `--space-12` (48px).
- Radius: 6 (small controls), 8 (buttons, fields), 12 (cards, rows), 16 (dialogs), full (chips).
- Controls: 28, 36 and 44px high. On touch screens buttons and fields are 44px and fields use 16px text.

## Components

| Component | Classes | Notes |
| --- | --- | --- |
| Button | bare `button`, `.primary`, `.ghost`, `.danger`, `.danger.solid`, `.warn.solid` | A bare button is the secondary. One primary per view: on a page of cards, such as Settings, each card's action is a bare button unless it is the one thing the page is for. A state is never a button that cannot be pressed: it is a chip on the line of what it describes, such as "in use" beside the RPC URL's label. A field's own action, such as Send's Max at the Amount field's end, is a bare `.sm` button. A list's action with nothing to act on is left out, not shown greyed, on a desktop and a phone alike: the notifications show Mark all read only with something unread, Clear only with something to clear, and their filters only once something is filed. `.ghost` is for Cancel, Clear, Dismiss. `.danger.solid` only confirms a destructive dialog. `.warn.solid` goes ahead with something the app could not check, such as Sign on a request it could not put in words. It sits beside the primary, which stays on the safer way forward. A banner's action, such as Rebuild in Review and Sign, is a bare button; where it is the only way forward, the bar's primary disabled until it is done, it is the `.warn.solid`, never a second brand-filled button. A row's actions in a list are `.sm` and bare; only the one opened row, such as an opened proposal, fills its own primary |
| Button size | `.sm`, `.icon-btn` | An icon-only button needs `title` and `aria_label` |
| Link button | `button.link-btn` | A button inside a line of text that reads as a link, such as Inspect under Summary's instructions |
| Field | `label` wrapping `input`, `select` or `textarea` | `label.check` for a checkbox row |
| Tabs | `.tabs > .tab` | Views of one area |
| Segmented | `.segmented > .tab` | Two or three exclusive options |
| Filter pill | `.tab` in a `.chip-row` | Narrows a list |
| Chip | `.chip` with `.kind`, `.selected`, `.ok`, `.warn`, `.danger`, `.info` | Read-only label. Its text is lower case ("signed", "succeeded", "current", "built-in"), except proper names and acronyms ("Squads v4", "USDC"). `.selected` (`SelectedChip`) is the active one of several, such as the wallet the app acts as ("current") or the RPC in use ("in use"): outlined in the brand's colour, with a check before its word. `.kind` says what a thing is ("Squads v4 · 2 of 3"), filled in the brand's colours, so a filled brand chip is always a kind. The status colours keep their meanings: green is for verified, local or done ("signed", "succeeded"), never for chosen |
| Steps | `.sign-steps > .sign-step` with `.done`, `.current`, `.running`, `.blocked`, `.failed`, `.unanswered`, `.skipped` | Review and Sign. A mark, a name and a word for its state; on a phone only the current step keeps its name. A step that cannot happen is `.skipped` with a word that says why, never "next": an offline app's Share to submit, for a transaction no other device takes, reads "cannot be shared" |
| Network status | `.status` with `.online` (answered), `.offline` (unreachable), `.probing` | An online app: the foot of the sidebar on a desktop (its dot alone in the icon rail); on a phone, above the tab bar and only while something is wrong |
| Offline marker | `OfflineMarker { short }`: `.status.offline-mark` | An app with no network (Airlock Offline, the phone's offline mode), in the network status's place: the sidebar's foot on a desktop, "Offline · never connects"; on a phone the top bar, in the bell's place, "Offline" alone (`short`). A hollow mark, not a status colour: nothing is wrong. Its lock screen says so in one line under the heading. Such an app never offers what needs a network, not even disabled: no Submit, no Check online, no Balance column, and no words that send the person to a button it does not have. Wherever it explains itself it uses one phrase, "this app never connects" ("Not simulated: this app never connects."), never "this device is offline" or "never reads the chain", which the online app keeps for a node it cannot reach |
| Lock | `.lock-toggle` in the top bar | Unlocked, the usual state, a quiet padlock icon. Locked, the state to notice: `.locked`, amber with the closed padlock (against the open one) and the word "Locked", the same on a desktop and on a phone, named "Locked, unlock vault". An amber icon alone could be read as "tap to lock". On a phone the top bar keeps the wallet's name and short address locked and unlocked; the word takes room from the short address first, which is cut at its end or not drawn, never from the name or the word. Its tooltip and accessible name say what pressing it does. Every unlock card, the lock screen's and the prompt's, has one quiet line under its title: what this unlock is for, or else `UNLOCK_LINE` ("Unlock the vault to sign with its keys and change its wallets."); in an app with no network the offline line follows it. The lock screen's way out is **Skip** and a prompt's is **Cancel**: Skip cancels nothing, it opens the app with the vault locked, so the lock screen's line says so after `UNLOCK_LINE` (`SKIP_LINE`, which ends with `LOCKED_NOTE`'s clause word for word: both are built from one macro); Cancel drops the one thing the prompt was asked for. Both cards end as a dialog does: on a desktop both buttons at the trailing edge at their natural widths, the way out a `.ghost`; on a phone two equal halves. While locked, a pane that says so uses `LockedNote`, one sentence on a desktop and a phone |
| Message | `p.note`, `p.warn`, `p.error` | Result, caution, failure |
| Empty state | `Empty { glyph, text, compact, children }`: `.empty` | When a list has nothing to show: an icon, a sentence that opens by saying it is empty and then says what will be listed or how to make the first ("No stake accounts yet. New stake creates one, and delegates it to a validator."), the same on a desktop and a phone, and an optional action as its children. One arrangement: a dashed box, left-aligned, the icon at the left, then the sentence, then the action at the trailing end. `compact` only tightens the padding, to a row no taller than one of the list's entries, for a group among others (the Wallets pane's groups, the notifications, a multisig's proposals). Plain muted text is not an empty state. An empty list that is itself the way to add the first entry, such as Build's instruction tile, stays a button and says so in words beside its plus; alone, it is laid as the `.empty` row (its height, the plus where the row's icon is, the words beside it from the left) and as wide as the list it starts |
| Card | `.card`, `.card.auth` | Groups one topic on a page |
| Stats | `.stats > .stat` | Transaction summary |
| Row | `.book-row`, `.wallet-row` | List entries. Row actions appear on hover or focus, always on touch |
| Account | `li.seed-entry.seed-card` holding `.seed-head` and `ul.tree.seed-body`; `li.seed-sub.seed-card`; `li.wallet-row.wallet-compact` | The Wallets list's account, as one card: its header is a chevron (`.seed-fold`, `aria-expanded`), its name, the `current` chip when the app acts as one of its number 0's wallets (its tip says which one when it is not the default), then at the trailing end its + and its menu. Inside, its keys at number 0, one row each (`li.wallet-row.wallet-compact.key-row`, `KeyRowItem`, D27), in the order of their keys: Ed25519, then each post-quantum key added. A row's header is a wallet's line (`WalletLine`, `div.compact-wallet`, the one component every wallet line on an account's card is drawn with: its chips as `.chip.kind` whose tips say what they are and name the wallet, its notes, the address with copy, the balance and the line's buttons; the line's accessible name is the wallet's name). On a phone a wallet's line is two lines: its chips and notes at the leading end with its balance and buttons at the trailing end (Send as its icon alone, still named "Send" with its title; Details and Settings in the line's sheet of actions, or at that width in a build laid out for a desktop, such as the web build in a phone's browser, at the top of its three-dot menu as `.narrow-item`s), then its address with copy on a line of its own (on the phone build `CopyAddress`, shortened in the middle; elsewhere the whole address, wrapping within its line). No chip is cut: where the room is still short the balance breaks before its unit. Chips that do not fit beside the balance wrap under each other in their own column, never under the buttons, and none is dropped. A key's line is the same: its chip with **Add Vector wallet** and its menu, then the SHA-256 with copy. What sits under a line, such as a Vector wallet's warning, stays under it. The cards are a step tighter there: `--space-2` around the account's body, `--space-1` around a sub-account's, a key's row `--space-1` by `--space-2`, and `--space-1` between the cards of a body. It shows the wallet that stands for the key: the key's own wallet until another of the key's wallets is made its default from that wallet's menu ("Make default", whose tip says it is that key's default). A line has one kind chip (D32), which says what it is and the scheme of its key (`SeedKind::chip`, `row_chip`): the scheme alone for a key or its own wallet (`Ed25519`, `Falcon-512`), `EPS · Ed25519` for the programmatic signer, `Vector · Falcon-512` for a Vector wallet. No line has a `Key` chip or an icon for its kind. No chip marks the number's default wallet (D33): it is always a row's header, and a collapsed card shows it. A wallet that cannot act, a signer with no nonce account, a Vector wallet not initialized on this cluster, a Vector wallet whose account was moved on chain to another scheme or key, or one whose address holds what Initialize cannot make into its account, says so in one way (D34, `NotSetUp`): an info `NoteTip` beside its chips that says what is missing and to make it in the wallet's settings (for a moved or unusable account, that the wallet can no longer act for it, with no step to take; its Settings say why), no balance, and **Send** disabled with the reason as its title. Its line has no step of its own: Create nonce account and Initialize are in its Settings. Under the header, inside the same card (`.key-row-inside`, each line under a `--border` rule), the key's other wallets, each a `WalletLine` led by its own chip: `Ed25519` for the Ed25519 key's own wallet, `EPS · Ed25519`, `Vector · Ed25519`; then the wallets of no account its own wallet controls, by what holds them. A post-quantum key with no Vector wallet has the key itself as its header (`KeyLine`, `.key-line`: `KeyHash` for the SHA-256 of its public key labelled "SHA-256" with a copy button that copies all of it, shortened in the middle on a phone, no balance and no Send, **Add Vector wallet** as a bare `.sm` while Vector is on, and a menu of Copy public key and Remove key; named "ML-DSA-44 key of Treasury"); once its Vector wallet is here that wallet heads the row and the key's line, chip `Falcon-512`, is inside. A key's hash is never drawn as an address, and the hash carries no tip repeating it. Wallets at a path of their own, and those they control, are lines of their own after the rows (`li.wallet-row.wallet-compact`). Then each sub-account as a card of its own on `--surface-2`, headed by its name alone, "Payroll", or by "Sub-account 2" while it has none (D31: its number is never shown beside a name), whose menu ends with **Remove** (`.danger`), disabled with its reason as its title while it has wallets or notes one closed. The account's menu's **Add sub-account** opens a dialog titled for the number it adds, with a name that may be left empty. The + (`.seed-add`, named "Add a key or a wallet to …") opens a menu, or a sheet on a phone, of the keys not added, then the wallets not added whose key is here, each with what the chain has there, under `.add-kind-group` headings "Keys" and "Wallets"; picking one says what it is doing, and for XMSS that it takes a few seconds. Adding a key while Vector is on opens `VectorAskModal` (`.modal.vector-ask`): the scheme and the hash in two lines (`.vector-ask-key`), one line on what a Vector wallet is, what the chain has at its address, and **Not now** (`.ghost`, Escape too) then **Add Vector wallet**; focus stays inside it; it is not drawn when nothing is left to add or nothing can be added here. Once an EPS or a Vector wallet is added there, from the +, from a key's line or from that dialog, and the read after it says it is not set up yet, `InitAskModal` (`.modal.init-ask`, the base `.modal` and nothing of its own) asks to set it up (D30): a title that names it as its row does ("Initialize Vector · XMSS of Treasury?", "Create the nonce account of EPS of Treasury?"), a lede of what it needs and why, one muted line on who pays and that it is reviewed first, a refusal as `.error` under them, then **Not now** (`.ghost`, Escape too) and **Create nonce account** or **Initialize**, which says "Preparing…" while it builds. Focus stays inside it, and it waits while the key's dialog is open. Before an XMSS wallet is added where another copy of the account's words may have signed with its key, and the chain shows no use of it, `XmssQuestionModal` (`.modal.xmss-ask`, the base `.modal`; `XmssAskModal` on the list, and over Add wallet's form for **An account of this vault**) asks whether that key ever signed elsewhere: a title that names the wallet as its row does ("Has the XMSS key of Vector · XMSS of Treasury ever signed elsewhere?"), a lede of why it is asked and what a leaf used twice gives away, one muted line on what the chain said (or that it could not be checked), one muted line on what each answer does, then **Cancel** (`.ghost`, Escape too, which adds nothing), **No, never** (bare) and **Yes, or not sure**, the primary, which has the focus: the safe answer is the easy one. Focus stays inside it. Collapsed (`.collapsed`), a card keeps its header and the header line of the row that holds its default wallet; an account collapsed hides its sub-accounts. A key that controls signers or Vector wallets is one card the same way (`.wallet-group`). Entries of the list carry a `.chip.kind` of what holds them (`seed`, `multisig`, `key`, `offline`, `hardware`, `vector`, `signer`), which the filter pills above the list narrow by |
| Table row | `.ab-table` holding `.ab-columns` and `ul.book-list.ab-list` of `li.ab-row` | The Address Book: one entry a row on shared columns (kind, name and tags, address, copy, balance, menu), under a row of column labels and, with every kind listed, a `li.ab-kind-head` per kind. A row's actions are in a `PaneMenu` at its end, in sight at rest |
| Dialog | `.modal-backdrop > .modal` | A bottom sheet under 640px. Its last row of buttons reads the same on every screen size: what dismisses first (Cancel or Close, `.ghost`), then other secondary actions (Clear), then the one primary last, at the trailing edge. A destructive confirmation is Cancel, then the `.danger.solid`. The order in the markup is the order on screen, so the tab order agrees: never `row-reverse`. A footer with a button at its other end keeps it there; the order applies to the trailing group. A dialog with a button that saves or sends is left by **Cancel**; **Close** is only for one with nothing to keep, such as Details or a share dialog. No line above the last row, on any dialog or sheet. The lock screen's card ends the same way |
| Phone sheet | `PhoneSheet { label, title, on_close }`: `.phone-scrim` and `.phone-sheet`, with a grab handle and `.phone-sheet-title` | The phone's top bar and tab bar menus: the wallet picker, the notifications and More. Over a scrim that closes it. A sheet from the top bar runs to the bottom of the screen, over the tab bar; More stays docked on the tab bar, which stays undimmed |
| Accordion | `Accordion { title, open }` | Optional detail |
| Pane menu | `PaneMenu { label }` holding `button.pane-menu-item` with `role: "menuitem"` | A pane's less used actions, behind a three-line button at the end of its header. It closes on a choice, a press outside or Escape. `glyph: Glyph::More, small: true` makes it the three-dot menu at the end of a row's buttons, as on a wallet card. On a phone a pane's menu and a row's three dots open a bottom sheet instead (`ActionSheet`, in the kit's `ui/phone.rs`): a title, the same rows with icon and label, and Close right under them. A wallet card's sheet is titled with the wallet's name and also lists Details and Settings (`WalletRowMenu`); its three dots, drawn without a box, end the card's name line, and the balance shares its line with the card's buttons (`WalletFoot`) |
| Settings and details of a row | `button.icon-btn.sm` with `Glyph::Gear` and `Glyph::Info`, each opening a `.modal`; on a wallet card, `WalletRowMenu { wallet, dialogs }`, which a phone lists in the card's sheet of actions | What can be changed about a row's subject goes behind the wheel, in a dialog that keeps the choices until **Save** and says "Not saved yet" meanwhile. What can only be read goes behind the "i", in a dialog with **Close** and a button to the settings. The row itself keeps only what identifies its subject and what needs attention. An action that starts a transaction acts at once, wherever it is |
| Note tip | `NoteTip { label, text, tone }`: `.help.tip.note-tip.info` / `.warn` | A note or a warning too long for the row it is on, as a small round icon beside the row's chips: an "i" for a note, a triangle for a warning. It is a button named `label` (a few words: "No nonce account yet"), and `text` is its description and its tip, shown on hover, on keyboard focus and on a tap, and hidden again by a second tap, Escape or moving away. What the note asks to do stays a button of the row. An error from what the person just did stays visible text |
| Copy | `CopyButton { text }` | An icon. Its tooltip and accessible name say "Copy to clipboard"; it shows a check for a moment after copying |

## Addresses

Every address goes through `ui/address` in `app-ui-kit`. What to call it comes from `wallet_core::Directory`: a wallet's name wins over the address book's, and nothing makes a name up from the address itself. A test fails if `short_pubkey` is used anywhere else in the `app-ui*` crates.

| Category | Icon | Token |
| --- | --- | --- |
| Wallet · hot | flame | `--cat-hot` |
| Wallet · offline | snowflake | `--cat-wallet` |
| Wallet · hardware | device | `--cat-wallet` |
| Wallet · smart contract (Squads vault and multisig, programmatic signer, Vector account) | safe | `--cat-wallet` |
| Nonce | hourglass | `--cat-nonce` |
| Program | `</>` | `--cat-program` |
| Validator | server | `--cat-validator` |
| Token (mint or token account) | coin | `--cat-token` |
| Contact | person | `--cat-contact` |
| Unknown | circled `?` | amber |

| Density | Component | Shows | Where |
| --- | --- | --- | --- |
| Inline | `Address { pubkey }` | icon · label · short | Sentences and chip rows: Sign, the transaction view and its intent sentences, the titles of History's rows (no taller than their line), Proposals, browser requests, fact rows, stake authorities |
| Row | `AddressRow { pubkey }`, `AddressSelect` | icon · label · short · copy, then what the list adds | Pickers, checklists, lists. `full: true` shows the whole address: Inspect, and on Sign the accounts of an instruction no sentence explains (no IDL, or an IDL without a display form). `no_icon: true` leaves the kind icon out where every row has the same one (the Programs list); an address that needs care keeps it. `no_label: true` leaves the label out where the list shows the name in a column of its own |
| Copy capsule | `CopyAddress { pubkey }` | short · copy, one button | Where the address is the thing to press: an Address Book entry and a token account on a phone. It copies the whole address and shows a check for a moment |
| Full | `AddressHeader { pubkey }` | badge · label · what it is · whole address · copy | Wallet rows, address book entries, Programs detail, stake accounts. `no_address: true` leaves the address to the caller, as the Programs detail does to draw it under its pinned name. `short: true` shortens the address to one line: a wallet card on a phone |

- Without a label, an address shows its icon and short form only.
- Amber means nothing names the address, or its name is also another address's. A shared name adds an alert glyph, so colour is never the only sign.
- Hover, focus or a click on an inline or row address opens `AddressCard`: the whole address with copy, what it is, and what is known (balance, owner, multisig, fee payer, source). An unknown address offers to add it to the book.
- A note from the core that names addresses is a `wallet_core::Phrase`, drawn with `PhraseView`.

## Layout

`.app` is a sidebar and a main column. A page is `section.page` with a `.page-head` (title, lede, actions) and then cards or lists.

A page's head is its title, with a lede under it if it has one, then its actions on one row at the trailing edge, in one order: what filters the page (a select), then secondary actions (Refresh, always named so), then the one primary, then the pane's menu. On a phone every pane's head has one layout: the title on its own line, and under it one row in the same order, nothing stacked and nothing on the title's line. The filter takes the room that is left; with no filter the primary does (Add wallet, New stake), with the menu at the end. Every Refresh in the apps, a pane's or a dialog's, is `RefreshButton`: the refresh glyph, then the word on a desktop ("↻ Refresh"); on a phone the glyph alone, named "Refresh" for assistive tech and in its tooltip, except in a dialog's last row of buttons (`labelled`). The glyph turns while it runs, so the word never appears without it. On a phone it sits in that row on every pane that can refresh and never also in its menu; the pane says "Refreshing…" under the head while it runs.

| Width | Navigation |
| --- | --- |
| 960px and up | 232px sidebar with labels |
| 640 to 959px | 76px icon rail |
| under 640px | Bar along the bottom edge, sticky top bar |

A section has one name, the sidebar's, in buttons and running text alike: a button that takes a transaction to Review and Sign says "Review and Sign", and a hint says "in Review and Sign", never "in Sign" or "on Review". A tab's short label in a phone's tab bar ("Sign", "Contacts") is the only place a name is shortened. A phone's More sheet lists its sections in the sidebar's order.
