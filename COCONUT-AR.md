# Coconut Calendar Architecture Record (AR)

Last updated: 2026-12-29. Status: Gmail Push is the leading candidate; the desktop transport proof
covers creation, rescheduling and cancellation. Production integration is not implemented.

**Current leading candidate:** Gmail Push API.

**Designated fallback:** Alice accepts the invitation in Gmail; Coconut automatically syncs the
accepted event through Google Calendar's read-only API.

We're trying to bridge two independent systems while preserving user sovereignty.

This Architecture Record (AR) documents alternatives, decisions, experiments and unresolved risks.
It is historical and non-normative. The [specification](COCONUT-SPEC.md) remains the source of truth
for the supported design. Once the selected approach is proven and accepted for production, record
the winning design in the spec and retain the alternatives and evidence here.

## The problem

Bob invites Alice using Google Calendar. Alice receives the email in Gmail and already uses Coconut.
We want the invitation to appear as pending in Coconut automatically, without requiring her to open
Gmail, manually share an attachment, or accept the invitation in Google first. She should be able to
decide whether to accept, decline, or tentatively accept in Coconut later.

Design constraints:

- Preserve Google's existing spam protections and do not put untrusted invitations onto Alice's
  calendar automatically.

- Minimize interaction with Google after initial authorization.

- Keep calendar contents and credentials under Alice's control; avoid a central service reading
  emails or storing invitations if possible.

- Avoid duplicate events, unnecessary data access, and dependencies that undermine the core Coconut
  model.

### Non-negotiable privacy boundary (approved 2026-12-29)

**Google must not learn RAMP-native information it did not already possess simply because Alice
enables Gmail interoperability.** The automatic invitation integration is an inbound bridge, not a
Coconut-to-Google synchronization service.

- Google Cloud Pub/Sub may carry Gmail-originated account email, mailbox history ID and ordinary
  delivery metadata. Google already holds the underlying Gmail data. Google will also know Alice has
  authorized Coconut and when the integration requests or renews access.

- Coconut retrieves the relevant invitation directly from Gmail and parses it on Alice's device.
  OAuth credentials remain on the device; no invitation bodies or tokens are sent through the
  notification relay.

- No AIR identity or keys, RAMP contacts or relationships, Coconut-native events, shared calendar
  contents, availability, or RAMP-derived analytics may be sent to Google, including through
  payloads, identifiers, logs, telemetry or error reports.

- Keep the minimal email-to-device routing association outside Google Cloud, separate from RAMP
  identity and calendar state. The relay should send only a generic wake-up signal through APNs;
  avoid unnecessary retention of Gmail metadata.

- A future explicit RSVP or outbound invitation may send only the information Alice chooses to
  communicate to the external organizer or guest. That is a separate, user-authorized action, not
  permission to export unrelated RAMP data.

This is a production acceptance criterion, not merely a preference. If an implementation requires
weakening this boundary, reject it or return to the read-only accepted-event fallback.

## Approaches at a glance

| Approach | Status | Main trade-off |
| --- | --- | --- |
| Gmail Push API + automated filter | **Leading candidate** | Event-driven; broad OAuth and relay challenges |
| Google Calendar API after acceptance | **Designated fallback** | Alice must accept outside Coconut |
| Manual iCalendar import | **Shipped** | Requires user action each time |
| Calendar API with hidden invitations | Tested; insufficient | Email-only invite absent from API |
| Google Calendar: From everyone | Rejected | Weakens spam protection |
| On-device Gmail polling | Possible | Broad mailbox permission; background limits |
| Gmail filtered forwarding | Investigated | Forwarding setup and mailbox custody |
| Apple Shortcuts | Unverified | iOS-only; attachment/background behavior unclear |
| EventKit | Secondary | Depends on event reaching system calendar |

## 1. Gmail Push API approach

**Why it is promising:** It subscribes to mailbox changes rather than repeatedly searching Alice's
inbox. It can potentially discover the invitation while it exists only in email, independently of
whether Google Calendar has added it.

### Alice's experience

1. Alice taps Connect Gmail in Coconut and authorizes Google access once.

2. Coconut automatically creates a dedicated label and an invitation-matching Gmail filter.

3. Coconut registers a push watch for that label.

4. Bob sends an invite. Alice sees it as pending in Coconut once the app processes it. No action in
   Gmail is needed for ordinary incoming invitations.

### Technical flow

```text
Bob's Google Calendar
    | invitation email and .ics
    v
Alice's Gmail -> label-filtered watch
    | email address + history ID
    v
Google Cloud Pub/Sub (Coconut's project)
    | same Gmail-originated metadata
    v
Notification relay outside Google Cloud
    | generic wake-up (APNs)
    v
Coconut on Alice's iPhone
    | direct Gmail API history/message retrieval
    v
Local invitation parsing -> pending invitation
```

The production Cloud project is maintained by the Coconut developers, not by users. Alice only
authorizes Gmail access within Coconut. Pub/Sub does not carry calendar contents or the Gmail OAuth
token.

Google documents label-based watches, automatic labels and filter creation. Example filter criteria
could start with `filename:ics`; we confirmed that search found Bob's actual test invitation.
Google's documented `X-Google-Calendar-Notification:eventCreated` search did not find that
particular email in our earlier test, so it must not be assumed to cover every invitation. A narrow
synthetic filter was validated for creation, rescheduling and cancellation; a general production
matching rule still needs broader validation.

Relevant APIs:

- [`users.labels.create`](https://developers.google.com/workspace/gmail/api/reference/rest/v1/users.labels/create):
  create the dedicated label.

- [`users.settings.filters.create`](https://developers.google.com/workspace/gmail/api/reference/rest/v1/users.settings.filters/create):
  add a filter that only labels matching messages.

- [`users.watch`](https://developers.google.com/workspace/gmail/api/reference/rest/v1/users/watch):
  subscribe to changes involving that label.

- [`history.list` and push guide](https://developers.google.com/workspace/gmail/api/guides/push):
  retrieve changes since last known history ID, with catch-up on missed notifications.

### Costs and unresolved risks

- **Permissions:** `gmail.labels` for labels; `gmail.settings.basic` for filters; `gmail.readonly`
  for reading invitation attachments and watching the mailbox. Labels constrain the notifications,
  not the OAuth token's access. Read-only permission is mailbox-wide, and the settings scope is
  broad too. Public distribution requires restricted-scope verification. A server that handles
  restricted Gmail data can trigger additional security-assessment requirements. See [Gmail OAuth
  scopes](https://developers.google.com/workspace/gmail/api/auth/scopes).

- **iOS relay:** Gmail sends Pub/Sub notifications to server infrastructure, not APNs directly. A
  relay can translate an email address/history ID into a generic device wake signal, without
  receiving email bodies, invitations, or Gmail tokens. The relay still processes account metadata.
  We should see whether existing RAMP push infrastructure can serve this role. [Apple background
  notification
  documentation](https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app).

- **Watch expiration:** Gmail requires renewal at least every seven days, recommending daily
  renewal. Alice should not have to do this herself. On-device renewal avoids storing credentials on
  a server, but iOS background execution is not guaranteed if she rarely opens Coconut. On
  reopening, renew and reconcile missed changes. A server could maintain watches more reliably but
  introduces sensitive credential custody.

- **Spam:** The Gmail filter must only apply a label; it must never bypass spam, archive, forward,
  or alter Alice's other rules. Gmail's spam classification is imperfect. Treat all external invites
  as untrusted until accepted; exclude spam/trash, validate the iCalendar content, and keep pending
  items separate from committed calendar events or availability.

- **Reliability:** Push notifications can be delayed or lost. The app needs a history cursor,
  deduplication, recovery when history expires, and sync on launch. iOS can delay background
  delivery; instant import is not guaranteed.

**Evidence status (2026-12-29):** Live invitation creation, reschedule and cancellation discovery
and retrieval passed in an isolated desktop proof of concept. The iOS wake/relay and in-app pending
UI are not yet implemented.

### Live proof of concept: passed

- Created an isolated Google Cloud test project with Gmail and Pub/Sub APIs, one test topic and pull
  subscription, and the official Gmail service as topic-only publisher. No billing activation or
  production deployment.

- Created a testing-mode desktop OAuth client with the dedicated recipient test account as the only
  authorized test user; no personal Gmail read/settings permission was granted. A local PKCE flow
  validated the account identity before any mailbox setting was changed.

- Via API, automatically created a dedicated test label and filter matching `subject:"Coconut Gmail
  Push TEST" filename:ics`. The filter only applied the label. A label-filtered watch returned an
  initial Pub/Sub notification and a seven-day expiration.

- Negative control: sent a synthetic plain-text email with the test subject but no `.ics`. Confirmed
  it was in Bob's inbox, without the lab label. No push was observed in the pull check after
  delivery.

- Positive control: sent a real Google Calendar invite to the test mailbox. Pub/Sub received a
  signal whose decoded payload contained only the recipient's email address and a new mailbox
  history ID. The local history query returned one matching synthetic invitation; Gmail returned
  both `text/calendar` and `invite.ics` MIME parts, each 1,431 bytes. Verified `METHOD:REQUEST`,
  title, organizer, attendee, event time, UID and sequence 0. The recipient did not accept or
  manually share the invite.

**Conclusion:** The Gmail Push transport, automated label/filter setup and on-device retrieval are
experimentally demonstrated. This is not yet proof of all invitation formats, unknown-sender
behavior, spam handling, iOS background delivery, or renewal.

### Live invitation lifecycle: passed

The same synthetic event was rescheduled and then cancelled, with the recipient still not accepting
or manually sharing it.

| Action | Pub/Sub notification | iCalendar result |
| --- | --- | --- |
| Create | Received | REQUEST, SEQUENCE 0, 10–10:30 AM Central |
| Reschedule | Received | REQUEST, SEQUENCE 1, 11–11:30 AM Central |
| Cancel | Received | CANCEL, SEQUENCE 2, STATUS:CANCELLED |

All three messages were labeled automatically and retrieved from the matching Gmail history on the
local test computer. All had exactly the same iCalendar UID. Cancellation used UTC timestamps
equivalent to the rescheduled Central time. The original, moved and cancelled notifications were
acknowledged after processing; the organizer's test event is confirmed cancelled. This validates the
transport lifecycle, not Coconut's application-level reconciliation or duplicate-handling
implementation.

## 2. Google Calendar API and its hidden-invitation flag

**Original proposal:** Read Alice's primary calendar through the `calendar.events.owned.readonly`
OAuth scope. Use Google Calendar's `events.list` with `showHiddenInvitations=true` in the hope that
unknown-sender invitations would be visible to Coconut before Alice accepted them.

**Actual experiment (December 29):** Bob had sent a Google Calendar invitation for January 14, 2027,
9:00–9:30 AM Central. Gmail displayed an unknown-sender warning and said it had not been added to
Alice's calendar. Alice had not accepted it in Gmail; she had imported a separate private copy into
Coconut. We called the official Google Calendar API against Alice's primary calendar with both
`showHiddenInvitations=false` and `true` using the test title and a narrow time range. Both returned
HTTP 200 with an empty `items` array. Searching by the invitation's iCalendar UID also returned no
items.

**Conclusion:** The flag controls the visibility of event records that are already in Google
Calendar. It does not force emails to become calendar records. The unknown-sender test rules this
out as a reliable discovery path for all pending invites. [Google events.list
reference](https://developers.google.com/workspace/calendar/api/v3/reference/events/list).

### Designated fallback: sync after acceptance

Alice accepts the invite in Gmail. Google Calendar then contains the accepted event, and Coconut
reads it automatically using calendar-only OAuth. This is narrower and simpler than Gmail ingestion.
Coconut would use incremental synchronization and filter for accepted events; it should retain
stable source IDs, reconcile changes and cancellations and avoid creating duplicates. A
positive-control accepted invite test remains to be run.

**Limitation:** It does not meet the product goal of pending invitations appearing in Coconut before
any Google interaction. Nevertheless, this is the designated fallback.

## 3. Relaxing Google's invitation policy

Google Calendar has an option to add invitations from everyone instead of only known senders or
after the recipient responds. An independent architecture review suggested this could make new
invitations available to the Calendar API without querying Gmail. The setting is upstream and would
apply to new invitations; we did not change it or test it.

**Rejected:** The central problem: spam invitations could populate Coconut through Google Calendar.
We do not want users to weaken their existing Google Calendar protection. [Google Calendar
invitation settings](https://support.google.com/calendar/answer/13159188?hl=en).

## 4. On-device Gmail API polling

Alice authorizes `gmail.readonly`. Coconut periodically searches for invitation messages, fetches
calendar MIME parts or `.ics` attachments, and parses them locally. We can query only relevant
messages and avoid downloading unrelated mail. Our narrow `filename:ics` search successfully found
Bob's actual invitation.

**Why it could work:** The email is accessible even when there is no corresponding calendar record.
We already have a working iCalendar parser. On-device processing avoids an email-reading central
service.

**Why it is less attractive:** Repeated queries are unnecessary when there is no new invitation, and
polling in the iOS background is neither immediate nor predictable. The OAuth scope still authorizes
broad mailbox access. Gmail Push is a refinement of this same approach; polling/incremental catch-up
remains useful for recovery.

Google does not document an unattended invitation-only or per-label read scope. `gmail.metadata`
cannot read bodies or attachments and `gmail.addons.current.message.readonly` depends on interaction
with the add-on. IMAP requires broad mailbox access and does not solve the permission problem.
[Gmail scopes](https://developers.google.com/workspace/gmail/api/auth/scopes).

## 5. Gmail filtered forwarding

Create a Gmail rule that forwards only calendar-related messages to a dedicated destination, such as
a user-controlled mailbox or an invitation-ingestion service. This avoids the need for Coconut to
read every kind of message directly from Gmail.

**Trade-offs:** Verification of the forwarding address, reliable matching of new invitations and
updates, receiving infrastructure and handling spoofing. The destination service would receive
actual invitation email contents, potentially including private meeting information and RSVP links.
User-controlled hosting is possible but increases setup burden. Automatic forwarding does not
include mail Gmail classifies as spam. [Google forwarding
documentation](https://support.google.com/mail/answer/10957).

**Status:** Investigated; not implemented or tested. Avoid enabling forwarding to a central mailbox
without a clear privacy design and user choice.

## 6. Apple Shortcuts + App Intents

An email-arrival automation on Alice's iPhone could call a Coconut App Intent with relevant
invitation data. Apple documents email-triggered automations; a prototype would need to establish
whether the system sees Gmail messages through Apple Mail, can access the original `.ics` attachment
and runs while the phone is locked.

**Advantages:** Potentially no Gmail API token or server relay in Coconut. **Limitations:**
Additional setup, iOS-specific, uncertain attachment and background behavior. [Apple communication
triggers](https://support.apple.com/guide/shortcuts/communication-triggers-apdd711f9dff/ios). Not
proven; does not yet replace Gmail Push.

## 7. EventKit / system calendar integration

Coconut could read events from the iPhone's system calendar after Alice connects her Google account
to that calendar. This may avoid a direct Google API integration, but still requires the invitation
to become a system calendar event and may require broad calendar permissions. It is iOS-specific and
does not reliably discover email-only invitations. It could be useful for accepted events, not the
primary pending-invite requirement.

## 8. Manual share-sheet import (already shipped)

Coconut 0.1.6 can receive one timed `.ics` invitation from Gmail through iOS's native share sheet.
Alice previews the title, unverified organizer and time, then explicitly saves a private Personal
event. We tested Bob's real invitation, verified the event appeared at the correct time, and
confirmed re-import did not create a duplicate. No RSVP was sent.

**Status:** Working, released through TestFlight. It remains a useful manual fallback for any mail
provider. It is not the automatic discovery experience required by the product. [Coconut v0.1.6
release](https://github.com/Gus-Eisen/coconut-calendar/releases/tag/v0.1.6).

## Remaining validation

Use controlled test invitations and preserve existing Gmail and Calendar settings other than
explicitly approved test labels and filters.

- [x] Confirm the filter automatically labels a fresh real Google Calendar invitation without
      requiring the recipient to accept it.
- [ ] Repeat specifically with an unknown sender.

- [x] Register a watch for the dedicated label; verify Pub/Sub delivery without forwarding email
      contents.

- [ ] Extend negative-control tests: plain control email produced no observed push; spam/trash and
      additional unrelated messages still need testing.

- [ ] Integrate local `.ics` retrieval into Coconut's pending UI. Desktop retrieval and MIME
      decoding are verified; iOS integration remains.

- [x] Verify delivery of reschedule and cancellation for the same iCalendar UID with increasing
      sequence numbers.

- [ ] Validate app-level reconciliation and duplicate handling across repeated delivery, reschedules
      and cancellations.

- [ ] Test background delivery, subscription renewal, expiry, offline catch-up and Google OAuth
      verification obligations.

- [ ] Determine whether RAMP's existing push infrastructure can bridge events without holding Gmail
      tokens or calendar contents.

- [ ] Verify the privacy boundary before production: inspect network requests, Pub/Sub payloads,
      relay storage/logs and telemetry for synthetic RAMP-only canary identifiers; confirm no
      RAMP-native information reaches Google and no Gmail credentials or invitation contents reach
      the relay.

- [ ] Run a positive-control test for the accepted-event fallback.

**Decision rule:** Continue with Gmail Push only if it offers a genuinely usable onboarding flow,
robust enough delivery and acceptable privacy/security obligations. If these constraints cannot be
met, adopt accepted-event Calendar sync and retain the existing manual import feature. RSVP
transmission back to Google and outgoing invitations are separate milestones.
