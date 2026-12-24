# CCCC Shared Group v1 (Draft)

Status: draft, partly implemented. Implemented: roster, join keys, signed
event chains, chat and agent cards, direct-path replication, delivery to
agents, member-hosted relays, fetching attachments from their authors, leaving,
removal and stopping sharing (§4-§8, §11, §12, §14, §15).
Not yet: task and context replication and claim convergence (§9, §10); signed
Group settings, including Group-wide pause and title (§4, §9); terminal viewing
(§13). Until task and context
replication lands, each replica's tasks and context are its own. A task created
in a shared Group, for example by a tracked send, exists only on the instance
that created it.

A shared Group is one Group that several people take part in, each from their
own CCCC instance on their own computer. The owner creates it and hands out join
keys. Every member sees the Group in their own sidebar, writes to it, and adds
agents that run on their own computer. Members keep chatting while the owner is
offline.

This contract extends [CCCS v1](/standards/CCCS_V1) and the
[Daemon IPC v1](/standards/CCCC_DAEMON_IPC_V1). It reuses the instance identity
and iroh transport of [CCCC Connect v1](/standards/CCCC_CONNECT_V1). It does not
change Connect, Direct connections or device sessions.

## 1. Goals and non-goals

Goals:

- One Group, one conversation, many instances. Every member instance holds a
  full replica of the shared Group's events.
- Any member can write while others, including the owner, are offline.
  Replicas converge once they exchange events.
- Each member's agents run on that member's computer, with that member's
  accounts and quotas. No instance starts processes for another.
- Joining needs only a key: no account, public domain or Web Token.

Non-goals for v1:

- Replicating working directories through the event ledger. Each computer
  works on its own checkout. The LAN folder service uses separate
  versioned snapshots (§14).
- Sharing terminals by default, remote control of another member's agents, or
  running another member's tools.
- Large Groups. v1 is sized for at most 64 member instances and 256 agents
  per Group (§19).
- Chet participation. Chet stays local to each instance and does not read or
  write shared Groups in v1.

## 2. Terms

- **Owner instance**: the instance that created the shared Group. It alone
  signs the roster and Group settings.
- **Member instance**: an instance admitted by the roster, the owner's
  included.
- **Handle**: a member's short, owner-assigned name, 2-12 lowercase letters or
  digits, unique within the Group and never reused, even after removal.
- **Author**: the member instance that first appended an event. Its handle is
  the event's author.
- **Replica**: a member instance's local copy of the shared Group: an ordinary
  Group ledger plus the shared state in §9.

## 3. Identity and transport

The instance identity is the persisted instance Ed25519 key used by Connect and
Direct. A member is identified by its instance public key; the handle is a label
the owner binds to that key.

Transport is QUIC over iroh with ALPN `cccc-shared-group/1`. The endpoint key is
the instance key, so a peer's endpoint ID equals its roster key. Both sides
require the authenticated QUIC peer key to belong to a current roster member,
or, for a join, to present a valid key (§5). Direct paths are tried first. A
relay is used only when one is configured (§12).

Each request uses one bidirectional stream: a four-byte big-endian length, then
JSON. Frames are at most 14 MiB; the hello is at most 8 KiB. Handshakes and
writes have 10-second budgets and idle connections close after 45 seconds. A
connection is not standing authorization: every frame is checked against the
current roster.

## 4. Roster

The roster is the owner-signed list of members and the Group's settings
digest:

```ts
interface SharedGroupRosterV1 {
  v: 1
  group_id: string
  owner_key: string            // owner instance public key
  epoch: number                // increases by one with every change
  members: Array<{
    handle: string
    key: string                // instance public key
    name: string               // display name, descriptive only
    joined_epoch: number
    removed?: { epoch: number, final_seq: number }
  }>
  settings_digest: string      // SHA-256 of the owner's current Group settings
  dissolved?: boolean
  admins?: string[]            // reserved for delegated signing (§19.3); absent in v1
  sig: string                  // owner signature over the canonical JSON without sig
}
```

- Every instance verifies the signature and accepts only a higher `epoch`.
  The owner is the only writer, so rosters never conflict.
- The owner's own entry is always present and cannot be removed.
- Removed members stay listed, so their handles are never reused and their
  earlier events stay verifiable.
- Group settings travel as an owner-signed document whose digest matches
  `settings_digest`.

## 5. Join keys

In the Web sidebar, the owner opens **Group connections → Shared** from
the Group's menu and selects **Start sharing**. Once the folder
is ready, the owner chooses **Create and copy key**. The other person opens
**New → Join a shared Group**, pastes the key and selects **Join**. Only
the display name is optional. The Web downloads the shared folder automatically
and selects the Group. If an older key lacks the folder address, the owner
can copy the key again without rotating it.

The default invitation admits one instance within 24 hours. The owner can
choose more uses or a different expiry without adding an approval step.
The invitation panel tells the owner that a new member can read all shared
history from the moment sharing began. Addressed messages remain visible to the Group.

An owner can select **Copy** on a usable invitation after closing the panel,
refreshing the page or restarting CCCC. This returns the same invitation,
including its original addresses, expiry and use limit. Copying consumes no
use. When the owner address changes, create a new invitation with the
current addresses.

Older records with only a digest cannot reproduce their random secret.
For these invitations, **Copy** is disabled. **Reset** asks for confirmation
before replacing that one invitation. It leaves the clipboard unchanged.
Select **Copy** on the replacement to copy it.
The old key stops working. Its replacement keeps the original deadline,
use limit and existing reservations. Members already admitted stay in the
Group. Revoked, expired and exhausted invitations cannot be copied or reset.

The key has this format.

```
cccc-group:<base64url JSON>
{ v: 1, group_id, owner_key, owner_addr, key_id, secret,
  expires_at: RFC3339 | "never", max_uses: number | null }
```

`owner_addr` is the owner's iroh endpoint address: direct addresses, plus the
relay URL when one is configured. The owner stores `SHA-256(secret)` for
admission. New invitations also retain their public address snapshot.
The owner reconstructs the secret with HKDF-SHA256 from its instance seed,
a dedicated invitation domain and the immutable invitation fields, including
the random key ID and wire Group ID. The digest must match before release.
The owner never stores the plaintext secret in the key list.

Joining:

1. The joining instance imports the key through stdin or the Web dialog, never
   on a command line, and dials `owner_addr`.
2. It sends `join { key_id, secret, name, requested_handle? }`.
3. The owner checks the secret, expiry, remaining uses, and that the key is not
   revoked. It assigns a handle, writes a new roster epoch and replies with the
   roster, settings and the current version vector (§7).
4. The joiner creates a local replica with the same `group_id` and fetches the
   history from any member (§8).
5. The Web attaches the verified checkout as the replica's first active
   scope (§14). A member who selected another scope during the download
   keeps that selection. An explicit `path` from the CLI or an older client
   is still checked at join time and attached at admission.

The joiner validates the Group ID before using it as a path component and
checks for an existing Group again before creating its replica. Joining
requires the owner online. While holding the Group lock the owner reserves
a use for the joining instance key before publishing a signed roster. An
interruption between these writes may reserve a place until that instance
retries. No second instance may claim that place. A join
whose reply is lost is retried with the same `key_id` and instance key: it
returns the same handle and does not consume another use. A `group_id` that
already exists on the joining instance is refused. Revoking a key blocks new
joins only; members already admitted stay.

A valid key admits the joiner at once; there is no separate approval step.
To control who joins, limit `max_uses` and `expires_at`, and revoke the key
once everyone has joined.

## 6. Principals and identifiers

- **Agents.** The owner's agents keep their ordinary IDs, so an existing Group
  can be shared without renaming. The owner assigns a joining member a handle
  that no agent ID the Group has known starts with as `<handle>-`. Known IDs
  are its current agents, every sealed event's author and every agent card,
  removed ones included. For example, if an agent `bob-dev` exists, Bob joins
  as `bob2`. A member joining therefore never changes the owner of an earlier
  event. Invited members can supply ordinary IDs when creating agents.
  The host assigns `<handle>-<name>` once and uses the requested name as the
  default title. An existing prefix for that member is applied only once.
  For non-ASCII names or an assigned ID longer than 32 characters, the host
  uses the first 16 hexadecimal digits of the SHA-256 of the UTF-8 name after
  the prefix. It checks the final ID for collisions and reserved identities.
  Existing agents keep their IDs. Messages, agent cards and drafts use the
  returned `actor.id`. Every replica continues to enforce the member's
  namespace on import. A Group holds at most 256 agents across all
  members (§19.1), and adding one beyond that is refused.
- **Agent cards.** Each instance publishes a card for each of its own agents
  as a replicated `x.cccc.shared.agent` event: `actor { id, title, runtime,
  enabled, foreman }`, or `actor { id }` with `removed: true` when it is
  removed. A card never carries a command, environment or path. Other replicas
  keep the latest card per agent and accept its ID as a recipient. Cards of a
  removed member's agents are dropped.
- **People.** On the wire, each person is the principal `user:<handle>`, in
  `by` and in `to`. Each replica stores its own person as plain `user`, as
  every other part of CCCC expects. It stores everyone else as
  `user:<handle>`. The conversion is exact both ways, and signatures cover the
  wire form. The Web shows your own handle as "you". When an agent addresses
  `user`, the stored `user` is that agent's own person, which is
  `user:<its handle>` on the wire.
  A new local human send without a selected recipient addresses the first
  non-internal agent on that replica, in the Group's stored order. The host
  writes its exact ID into `to`. The owner uses the same rule as invited
  members. A local lead on an invited device remains a peer. If the first
  agent is missing, disabled, retired, over the limit or unavailable, the
  host does not substitute a different agent. It stores `group_chat: true`
  with the active human principals. Unaddressed agent messages and quoted
  sends without a target keep this human-only audience.
  All members can read replicated messages, including those that address
  specific agents. The Web composer lists agents and group selectors for
  one send. People remain visible as authors and agent owners. Pasted text
  alone cannot direct a task. Mail and requests for
  replies require an explicit recipient in a shared Group.
- **Replies.** Replying to another person in the Web keeps the quote without
  selecting a recipient. A reply may target a current remote agent in the same share
  by exact ID. The agent must have an enabled card and an active owner.
  A later withdrawal of that card prevents an old reply from reaching a
  replacement with the same ID. The Web keeps the quote when the user removes
  the last mention. It sends an ordinary Group message with `reply_to` in
  that case. The default audience of the reply operation remains unchanged.
- **Self-check.** An instance runs the import checks of §7 and §9 on its own
  event before signing it. An event that other replicas would reject is
  refused locally and takes no `seq`. Otherwise it would stall that author's
  chain everywhere.
- **`@foreman`** names the owner's foreman. On a member's instance every agent
  is a peer: the first-agent-is-foreman rule of an ordinary Group applies only
  on the owner's instance. A card's `foreman` flag counts only when the owner
  authored it. Local functions that need a foreman, such as managing notify
  rules or snippets, are done by the member's person on its own instance. **`@all`** and **`@peers`** span all members' agents.

## 7. Events and authorship

Shared Group events use the CCCS v1 envelope unchanged. Replication metadata is
carried in `data.sg`:

```ts
data.sg = {
  author: string    // handle
  seq: number       // 1, 2, 3, ... per author, no gaps
  hlc: string       // hybrid logical clock: "<unix_ms>-<counter>"
  prev: string      // SHA-256 of this author's previous event ("" for seq 1)
  sig: string       // author signature over the canonical envelope without data.sg.sig
}
```

- The author's daemon assigns `id`, `ts`, `seq` and `hlc` at append, as for
  any local event. The ledger reserves `data.sg` for its own sealer and the
  authenticated import path. Local callers cannot supply replication metadata.
- An outgoing Connect message uses the same local seal. Verified incoming
  Connect messages, Connect replies and cancellation controls stay local to
  the endpoint and consume no shared sequence. They remain subject to the
  replica's read-only check. See [Connect delivery](CCCC_CONNECT_V1.md#durable-message-transport).
- A verified delivery from another Group on the same instance keeps its
  qualified sender and stays on the receiving replica. Replies quoting the
  private relay also stay local. These writes require a writable replica
  and consume no shared sequence. A local relay cannot address a remote card.
- `prev` chains each author's events. Every author's stream is
  tamper-evident: an event cannot be altered, dropped or reordered without
  breaking the chain, and every replica verifies it on import.
- A **version vector** maps each handle to the highest contiguous `seq` held.
  Replication (§8) compares vectors.
- Each replica remains the single writer of its own ledger (CCCS §12). An
  imported event is appended unchanged to the local ledger. Local append order
  stays the authoritative order of that ledger. Different replicas may hold
  the same events in a different order.
- The Web may show an event's original time and mark one that arrived late.
  Everything that must converge is computed independently of append order
  (§10).

An imported event is accepted only if all of the following hold:

1. The signature verifies against the author's roster key.
2. `seq` is the next expected for that author, and `prev` matches the hash of
   that author's previous event. Later events wait until the gap is filled. An
   author that signs two different events with the same `seq` is reported to
   the owner. Replicas keep the first one they accepted and stop importing
   that author until the owner removes it.
3. The author was a member at that point: not removed, or `seq` at most
   `removed.final_seq`.
4. The author has authority for the kind and target (§9).

A rejected event is not appended and is not forwarded. The rejection is logged
locally with its author, `seq` and reason, and `shared_group_status` lists the
latest ones under `errors`. The event is never "partly" applied. A replica
does not fetch the same author and `seq` again from the peer that served the
rejected event, and it keeps syncing that peer's other authors.

A duplicate with the same signed content is harmless. Conflicting statements
are retained as evidence, with one pair per author. A replica checks both
signatures before pausing that author's imports. A damaged copy alone never
pauses an author. When caught up, the owner can compare equal-height chain
heads with a peer and request evidence, at most once per peer per 30 seconds.
The owner independently verifies both signed statements. This check is
best effort and needs a reachable peer that supports comparison. A different
hash alone is insufficient to establish a conflict.

### 7.1 Checked again on import

A replica never trusts that another instance enforced a rule locally. On
import it checks again:

- the author's signature and chain (`seq`, `prev`), and the roster epoch it was
  admitted in;
- the author's authority for the kind and target (§9), including the
  `<handle>-` prefix of agent IDs (§6) and `by: "system"`;
- `final_seq` of a removed author, including revocation of events it already
  holds (§15);
- the agent limit, by the `(hlc, author)` order (§19.1);
- the clock lead (§10).

An instance also runs these checks on its own events before signing them (§6
self-check).

## 8. Replication

- Replication is pull-based. Every few seconds, and at once after a local
  write, a replica sends each member it can reach a `sync` with its roster,
  version vector and addresses. The answer carries the peer's roster, version
  vector and known member addresses. The replica then fetches what it lacks, in
  per-author `seq` order. Each peer pass allows 10 seconds for network
  requests and at most eight fetches sharing a 512-event budget. The next
  pass rotates between authors and resumes from verified local progress.
  Empty, noncontiguous or stalled replies cause a retry delay for that source.
  Control frames are limited to 256 KiB and 32 concurrent requests per
  endpoint. A history response carries a contiguous prefix within 14 MiB.
- A `sync` ends any retry wait the receiver kept for the sender. It wakes the
  receiver to pull back only when there is something to pull: the sender's
  version vector holds a `seq` the receiver lacks, has not rejected from that
  sender and does not already hold waiting for its clock, or the sender brought
  a newer roster. An event held for the clock is released by time, and the
  periodic round retries it. Two idle members therefore do
  not wake each other. A local write wakes its own replica at once. A new event
  reaches every online member within about one round.
- Any member serves any author's events: they are signed, so they relay
  safely. A newcomer can catch up from whichever member is online.
- An instance syncs up to four Groups concurrently, with two peers per Group. A member that cannot be
  reached is retried after 30 seconds, doubling up to 5 minutes, so offline
  members do not slow a round down.
- Dial-back paths come from authenticated connections. Only the owner can
  introduce addresses for other roster members. Direct and relay addresses
  are validated and bounded. Member addresses are hints, kept per handle and never written to the
  ledger. The QUIC handshake pins each member's instance key, so a wrong or
  stale address fails rather than reaching someone else.
- A joining replica fetches the complete history, like a full ledger node,
  and verifies every author's chain. The fetch is resumable, in bounded
  batches, and the Group shows its progress. The Group is usable once the
  roster and settings arrive, while the history fills in.

## 9. Authority

The current wire allowlist contains `chat.message`, `chat.reaction`,
`chat.reply_request.cancelled` and `x.cccc.shared.agent`. The table also
describes local operations and future replicated kinds. A replica never
imports a local system notice, read cursor or runtime delivery as a shared
event. A member's agent card precedes its messages. A cancellation must
reference a request on the same author's chain and match its sender or the
sender's local human. A chat envelope must carry explicit recipients with a
valid audience. The local send path resolves the human sender's default
before sealing. An omitted audience from a direct ledger writer still expands
to the current people. An explicit `@all` still addresses all agents.

Local cross-Group lifecycle delegation remains limited to the operations
that resolve the caller's role in the source Group. Updating, deleting,
resetting or changing the target Group's preamble requires authority in
that Group. The same actor ID in a different Group gives no such authority.

| Kind | Who may author |
| --- | --- |
| `chat.message`, `chat.reaction` | any member, as its human or its own agents |
| any kind `by: "system"` | the owner only, except agent cards (§6). A member's own system notices stay on its replica: they are never sealed or replicated |
| `chat.reply_request.cancelled`, `mail.read` | the member whose principal the event concerns |
| `runtime.delivery` | the member hosting the recipient agent |
| `actor.*` | the member that owns the agent (§6) |
| task events | any member (§10) |
| `context.*` | any member |
| `group.*` settings, scope changes | owner only, as signed settings |
| roster and keys | owner only, outside the ledger (§4, §5) |

Group pause, stop and resume are owner settings. Pausing affects every
member's delivery. Each member can still pause or stop its own agents.

## 10. Convergence of mutable state

*Task and context replication is not yet implemented; this section is its
design. Chat and agent cards replicate today.*

Before enabling task replication, specify human permissions separately for
each operation. A claimed observation is not proof of another author's
history. Require verifiable dependencies for decisions that discard history.
A release must be authorized for its sender as well as naming the active
claim. The member ID decision below remains open.

Chat is append-only and needs no merge. Task and context state must reach the
same result on every replica whatever the order events arrive in. Task
lifecycle, claims, permissions and parent links depend on each other, so a
replica does not apply a task operation once, on arrival. It keeps every
operation as a fact and derives the state by replaying all of them in one
order.

- **Facts.** A member's context change is replicated as an
  `x.cccc.shared.context` event, sealed on its author chain. It carries the
  operations as the author's replica accepted them, with the inputs that
  depend on that replica fixed: the task ID a create was given, the time,
  parent and blocker references resolved to IDs, the explicit set of task IDs a
  delete targets (never recomputed from the subtree elsewhere), and for a
  claim a `claim_id` (event ID and operation index); an operation that ends a
  holding, such as a release, names the `claim_id` it ends. It also carries
  `observed`, the version vector of the author's replica when it wrote. Which
  operations take effect is still decided by replay. People appear as
  `user:<handle>`, and `client_request_id` is scoped to the original `by`
  principal, not to the whole instance. The local `context.sync` event stays
  local, as a summary.
- **Baseline.** When a Group is shared, the owner seals one baseline event: a
  snapshot of the owner's tasks and context, limited to the fields replicated
  in a shared Group, with the task number high-water mark, so numbers freed by
  earlier deletions are never reused. A claim held in the snapshot gets the
  `claim_id` `baseline:<task_id>`. An agent's private state, local paths and
  secrets stay local.
- **Replay.** A replica's shared context is the baseline with every fact
  replayed in `(hlc, author, seq, op_index)` order by a pure function. IDs,
  times and authors come from the facts; replay reads no local clock and
  allocates nothing. A fact that arrives late, a revocation (§15) and a change
  of `final_seq` rebuild the state from the baseline.
- **Two kinds of check.** Identity, signature and chain are checked on
  import, per event, and a failing event is rejected as a whole (§7.1).
  Permission, the current holder and whether a task exists depend on the state
  at that point in the order, so they are decided during replay, with the
  author's role and the task state replay has reached, never the receiver's
  local role. Replay applies each event's operations together or not at all,
  as a local context change is applied: if one operation does not hold, none of
  that event's operations take effect, and the reason is recorded. A claim that
  loses therefore also drops the update that followed it in the same event.
  The author's chain is never stalled. An update whose create is not yet in
  the order is skipped; once the create arrives and sorts before it, the next
  rebuild applies the update if its other conditions hold.
- **Claims.** The first claim in the order holds the task; a later claim in
  the same holding does not hold, and the losing claimant's replica tells its
  agent "claimed first by ..." once, when the outcome is first known. A
  release ends only the `claim_id` it names, so a loser's release changes
  nothing and never promotes a loser. Done, archive, reassignment away from
  the holder, deletion and the holder's removal end the holding; reopening
  does not revive it. The assignee a claim sets follows the winning claim,
  because replay writes it there.
- **Deletion and execution.** A delete D and an execution E (any change that
  sets `ever_executed`, such as starting a task) are concurrent when neither
  saw the other: `D.observed[E.author] < E.seq` and
  `E.observed[D.author] < D.seq`. Within one event, operations are ordered by
  `op_index`, so an execution earlier in the delete's own event is known to
  it. As locally, D may not delete execution history it knows of: if any
  target has execution history from the baseline, or from an execution that
  took effect and that D observed, D does not hold, and with it nothing of its
  event. A target whose only execution history comes from executions D did not
  observe is archived instead of deleted, and its holding ends; D's other
  targets are deleted as usual. Deletion tombstones the rest of its explicit
  ID set. A tombstoned task stays in the replayed
  state, hidden. When E reaches a task tombstoned by a concurrent D, E's whole
  event is judged against the task as if not deleted; if it holds, its
  execution takes effect and the task ends archived rather than deleted, with
  its history. An execution that saw the delete does not hold. So a
  concurrent delete and start end in the same archived task whichever sorts
  first: start first, the delete archives the task; delete first, the start
  archives it.
  Only an execution that took effect sets `ever_executed`; one that did not
  hold, or was revoked, does not. No update revives a deleted task. Restore
  keeps its meaning: it returns archived tasks only.
- **Links.** A parent link that would close a cycle, of any length, does not
  hold, and so neither does the rest of its event. After each step, replay
  clears references to deleted tasks: a child's dangling parent, and a
  `blocked_by` entry naming a deleted task. This cleanup is deterministic and
  is not an operation that can fail.
- **Versions.** `if_version` and `if_task_rev` guard local writes only. A
  rebuild advances a task's local `rev` and raises notifications only when
  that task's final state changed. A late fact may change it, as an earlier
  claim arriving late changes the holder. A repeated import or a fact that
  leaves the final state as it was changes nothing visible. Rebuilds from
  history older than this replica's join (§11) raise no notifications and
  start no automation.
- **Task IDs.** The owner's tasks are `T<n>`. *Members' task IDs are pending a
  decision.* Each author keeps its own high-water mark, so tasks created
  offline never collide.
- **Upgrade.** When an existing shared Group turns on task replication, each
  member other than the owner moves its earlier local tasks to a read-only
  archive on its instance. They are not replicated and take no part in ID
  lookup. The owner's tasks go into the baseline. Ledger order differs between
  replicas (§7), so references are not judged by where they sit in a ledger.
  Every task reference written once replication is on carries an explicit
  shared scope. A reference without it is an earlier one: only the instance
  that wrote it resolves it, against its own archive, and if that archive
  does not hold it, as on the owner, it too shows the history entry; every
  other replica,
  including one that receives the event late or joins later, shows it as a
  history entry with its original title, which cannot be opened or edited.
  Earlier references never read the title or status of a shared task with the
  same ID and never join the shared tasks' reverse index. An earlier reference
  is never rewritten.
- **Group settings.** Title, topic, scope changes and Group-wide pause, stop
  and resume (§9) travel as an owner-signed settings document whose digest is
  the roster's `settings_digest`. A replica accepts a settings document only if
  its digest matches the roster it holds, and accepts the roster and its
  settings as a pair. A newer roster's removals and dissolution apply at once.
  Until settings matching the current epoch's digest arrive, the replica holds
  delivery; an older settings document arriving late does not release it.
  Attached directories and starting or stopping local agents stay with each
  instance and are not Group settings.
- **Reply-request obligations** close on the earliest qualifying reply or
  cancellation by `(hlc, author)`.

HLC rules: on append, `hlc = max(local wall clock, highest hlc seen) + tick`.
Each author chain must advance its clock. An event whose `hlc` is more than 5 minutes ahead of the receiver's clock is
held until the clock catches up or a later event confirms it. Every round,
each replica imports the held events that have come due, through the ordinary
checks, so they are released even while their sender is offline. One fast clock
therefore cannot win every conflict.

## 11. Delivery to agents

Each instance delivers only to its own agents, through the existing delivery
path.

For a new agent, an explicit history read can include earlier signed chat
from the current active share. Revoked events, private periods and earlier
shares stay outside this extension. Reading that history neither creates
work nor changes inbox cursors.

An authenticated connection can carry requests in either direction. To
report device delivery the sender reads back the signed event at the
peer's advertised position and checks it against its own chain. A peer's
advertisement alone, or an open connection, is insufficient. The local
status reports the current `wire_group` and each active peer's verified
`received[author]` position. The position belongs to this share and this
peer identity. It proves neither human reading nor agent execution.

History is never pushed into an agent's context. An event reaches an agent only
if it was appended after that agent joined the Group, and it is addressed to the
agent or broadcast. The replica keeps imported history in its ledger without
creating synthetic delivery or read receipts. These events create no Inbox entries,
no runtime deliveries, no reply obligations for local agents, and no unread
counts. The same holds for events that arrive late but were authored before
the agent joined. An agent reads older history only on demand, through
`cccc_message_history` and the existing bounded reads. A replica records
when it joined. Events whose `hlc` is earlier than the replica's `joined_ms`
are history. Immediate delivery, unread counts and catch-up after a restart
all use this same boundary. If an older member's Group document lacks the
boundary, its first load uses the saved replica state without waiting for a
roster update. New messages from other authors reach a local agent like local ones;
delivery is never duplicated across instances. A recipient agent hosted by an
offline member receives on that member's next sync. v1 does not replicate
`runtime.delivery`. The sender sees the message as sent, and the delivery state
of an agent shows only on the instance that hosts it.

## 12. Relays

Members on different networks need a relay when no direct path works.
Members host the relays; no third-party relay is used.

- **Hosting.** A member hosts a relay while its device relay is in effect: HTTPS
  remote access is on, the relay switch is on and its device gateway runs. The
  relay is the gateway's existing one, served at the public Web URL. An
  instance that has never started its gateway hosts no relay, but still uses
  other members' relays.
- **Admission.** The relay admits a connecting endpoint when its key is an
  active member of some shared Group in which the hosting instance is itself an
  active member. iroh-relay decides only on connect, not per pair of peers, so
  two admitted members of different Groups could exchange packets through it.
  They still read nothing of each other's Groups: QUIC pins each peer's key,
  and every request is checked against that Group's roster (§7). The relay
  re-checks admitted endpoints every second and disconnects one that is no
  longer an active member of any such Group. Removal from one Group leaves
  sync in the other Groups the two still share untouched.
- **Joining.** A joiner is in no roster yet. It presents its join key to the
  owner's relay as the relay auth token
  `cccc-shared-group:<group_id>:<key_id>:<secret>`. The owner's relay admits it
  while the key would admit it to that Group, without using the key. The grace
  is tied to that invitation: the relay checks it again every second and ends
  it once the joiner is in that Group's roster, even as a removed member, once
  the key is revoked or expires, once the Group is dissolved, and after two
  minutes at most. Membership is then judged across all Groups as above, so a
  member removed right after joining loses the relay within a second, while a
  removal from another Group does not affect a new invitation. Only the owner's relay
  honors a join key; the join key's `owner_addr.relays` carries the owner's
  relay.
- **Home relay.** Each endpoint is reachable through one relay, its home relay.
  A member that hosts a relay takes its own. Any other member chooses among the
  relays other members advertise, at most 8; a pending join adds the owner's
  relays.
- **Advertising.** A member advertises its home relay URL in the same
  `addresses` list as its `ip:port` entries, in `join` and `sync` requests.
  Replicas keep at most 2 relay URLs per member. A replica that predates relays
  keeps only the entries that parse as sockets, so the frames are unchanged.
- **Dialing.** A connecting member gives iroh the peer's direct addresses and
  its relay together. iroh tries the direct paths and moves the traffic off the
  relay once a direct path or a hole punch works. A peer is reached through its
  own home relay, which may be any member's; v1 does not try each advertised
  relay in turn.
- If no relaying member is online, members on different networks reach only
  peers with a direct path. They catch up once a relay or direct path
  returns.
- Relays carry only end-to-end encrypted QUIC and cannot read Group content.
- v1 reaches relays directly; it does not yet use a configured HTTP proxy.

## 13. Terminals

Terminals are never replicated. A member's terminals are visible only on that
member's instance by default.

The owner may ask to view a member agent's terminal. The member's instance
shows a consent prompt. The consent names the agent, grants read-only viewing,
and can include input as a separate choice. The member can withdraw it at any
time. Consent is local state on the member's instance, and the owner's view
ends within 10 seconds of withdrawal. The stream uses the `term_attach`
semantics over a dedicated QUIC stream.

## 14. Attachments and files

Each signed chat event describes its attachments by SHA-256 and byte length.
The limit is 14 MiB per attachment. Chat history can sync without the file
contents. On a local miss, Web preview or download and a member's
`cccc_file` read request the contents from the instance that signed the
message. The normal local blob route serves the verified file, including
HEAD and byte ranges. Exhibit mode only serves files already on disk.

The optional `attachment` request uses an authenticated stream. It names
the wire Group, event ID, author sequence number, digest and chunk offset.
The sender checks membership, the current share and its own signed event
before each response. Only the author's own attachment at the canonical
content-addressed path qualifies. A digest in a third party's message
cannot authorize access to a local file. Other replicas do not serve
cached copies on behalf of the author.

Each response carries its offset and at most 4 MiB of file data encoded as
base64. Even an empty file requires a response. The recipient stages the
bytes, checks the length and digest and rechecks the source before making
the file visible. An older or offline sender leaves an uncached file
unavailable. The reader can retry without resending the message. Leaving
prevents new fetches and does not recall bytes already downloaded.

### Shared folder

Members exchange the folder over the same authenticated connection as the chat.

- **Saves.** Each save is a signed record: author, number in the author's own chain,
  the saves it builds on, and the complete list of paths with their content hashes.
  Records and file contents never change. A member accepts a record only if the
  author's signature and the content hashes match.
- **One result.** Every member computes the current version from the records alone, so
  equal records always give equal files. Changes in different places merge. For
  the same lines, all members show the same choice and keep the other one as an
  open conflict. Settling it is another signed save.
- **Merging.** One agent at a time gets copies of both versions and their common base
  in `.cccc/conflicts/<id>/` of its own folder, which is never shared, and a notice. It
  writes the result to `merged` there. Where a folder or another spelling of the name is
  involved, it can only keep both or leave things as they are. The save names the agent and builds on the version
  the agent got, so later edits merge with it.
- **Who merges.** Work follows what agents do now (see Presence). A free agent gets at
  most 20 conflicts and no more until it is done with them. It keeps them as long as it
  works. The next one is asked at once when it stops, waits for a person, or ends its
  turn without a result. Busy agents get nothing; whoever becomes free first takes it.
  The member whose change was set aside comes first, then the other one, then the rest
  by handle, unless a later one has a free agent and the earlier ones do not. Members tell
  each other `taken`, `ready` (free, but not its turn), `waiting` or `passed` per conflict.
  A member that said nothing for 30 seconds, and an agent whose runtime does not report its
  state, get ten minutes. An agent that gave no
  result is asked again after 10 minutes with the same copies, and hourly after the first
  hour. People choose only if no active member has an enabled agent, or after an hour.
- **History.** Every record stays, so members can look at each change and bring back an
  earlier version of a file or of all files of a change. Going back is a new save.
  Records carry no time; the time shown is when the record reached this instance.
- **Exchange.** Any member can serve all records, including those of others. The owner
  does not have to be online.
- **Local folders.** A folder is saved after five quiet seconds. A large deletion
  waits for confirmation. Files that `.gitignore` excludes, credentials, build output
  and new files under `vendor/` stay local. Files that the project already tracked
  at the first import are shared even if `.gitignore` or the `vendor/` rule matches them.
- **Upgrade.** The owner imports the published version of the earlier store and the
  version each draft started from, and signs that list. A member continues a draft
  only after all imported versions arrived. The earlier store is not changed.
- **Leaving.** The folders stay in place and stop syncing. Copies that others already
  have cannot be recalled. The owner signs the number of the last save that counts for
  every removed member, before it accepts anything else, and members pass that on. Later saves count nowhere and disappear
  from the folders, except where another member already saved a version that builds on
  them. When a member leaves by itself, the owner first gets its remaining saves, for at
  most two minutes.

### Presence

In every round a member asks each member it reached for its `presence`: the state of its
own agents (`free`, `working`, `blocked` when waiting for a person, `stopped` or
`unknown`) and what it does about open conflicts. It is kept in memory only, never enters the
ledger, and counts as `unknown` after 30 seconds. A member can only speak for its own agents.
Instances up to version 0.4.85 refuse the request and stay `unknown`.

### Shared folder of earlier versions

This applies to Groups whose owner has not converted the folder yet.


In **Group connections → Invite to Group**, the owner's explicit share action also starts
the folder service. The daemon restores active shares independently of the Web.
The first explicit share imports
regular files from the current commit of the active project. Without a repository
or a commit the folder starts empty. The service puts the files
into a private bare Git repository on the owner with SHA-256 object IDs.
Members use the same signed roster and wire protocol across platforms.
Revisions are opaque. When converting a pre-Git store, the owner preserves
the previous identifiers for imported heads. Only matching heads accept
pending edits. Publishing requires the reviewed draft to descend from the
current main. A missing exporter or failed import leaves the old store intact.
Paths on the wire use
forward slashes. Windows uses a fixed NTFS stream for executable metadata.
Uncommitted changes, links, submodules, ignored
build directories and most hidden files are excluded. Eligible tracked source
under `vendor/` is included. A draft sync can edit these files, but skips
new files under `vendor/` that were absent from its checkout. Resuming the service
reuses its last shared history. A publication changes the shared main
revision and leaves the owner's original Git working tree untouched.

The Web only offers invitations with a `#workspace=<IPv4>:<port>` suffix.
The Web and CLI split that hint from the ordinary key before calling the
daemon. Admission still uses the original key. After admission, the daemon
downloads the published version to `CCCC_HOME/workspaces/<wire-group-id>/project`.
A failed download can be retried without spending another invitation. The
CLI still accepts keys without this hint and supports `--workspace`. If an older
replica lacks a binding it can request the LAN endpoint from the authenticated
owner with a separate `folder` request. Older owners can refuse that request
without breaking chat. A pre-existing chat-only owner starts with an empty
store rather than automatically publishing a local source directory.

The service uses a separate direct QUIC endpoint and the signed membership
of the current sharing generation. Each active member can read all branches.
Only the instance that owns an enabled agent may write its draft. Only the
owner can publish. The owner checks the exact reviewed draft revision and
expected main revision under the write lock.

The daemon reconciles active memberships and enabled local agents, including
after restart. A member with no local agent already receives draft previews.
New managed agents without a custom directory get an isolated draft before
launch. On restart the daemon verifies membership and restores enabled agents
in their configured directories, even if the folder service is still offline.
Background draft assignment waits for restoration and respects running
processes, saved conversations, explicit directory selections and native
sessions. Missing directories and incompatible conversations still follow
the normal launch checks. Each watcher emits `workspace.updated` JSON for peer saves and
publications. A watching actor's MCP bootstrap, group details and inbox reads
can include recent `workspace_updates` metadata. Changes are coalesced by
branch and do not create messages or overwrite another agent's work.

The optional `preview` flag on a draft update enables the authenticated
`draft` request on the same direct connection. An older owner omits this flag.
Each replica caches the small files saved since preview tracking began, by
sharing generation and branch. Each page belongs to the requested revision.
The immediate successor sends just its changes. After a gap, the watcher
retrieves all current preview files for that branch. A file above 1 MiB
invalidates its earlier preview and remains available through explicit fetch.
The watcher verifies content digests before exposing the staged directory as
`preview_path` in the local event and MCP summary. The current and preceding
views are transient. Publication and full checkout continue to use the
authoritative project store.

Snapshots use a fixed revision, compressed chunks, a full archive
digest and a staged checkout. The service sets no project byte or file-count
quota. A matching partial download can resume. The owner retains partial
uploads for a short idle window. An expired upload or a service restart
requires resending that batch. Local deletes are never propagated automatically.
See the [CLI reference](../reference/cli) for commands.

## 15. Leaving, removal and stopping sharing

A read-only replica delivers nothing to its agents, as a paused Group does:
not imported events, not unread messages refilled after a local resume, not
work already queued. A local resume does not lift it. Work already handed to a
runtime finishes under the ordinary delivery rules.

Leaving, receiving a removal or receiving a final roster stops folder workers
and clears the replica's managed checkouts and previews. Only verified copies
inside the current sharing generation are eligible. A pending or changed
checkout is moved under `workspaces/recovered/<wire-group-id>/`. Manual
downloads, user-selected paths, the owner's source tree and history remain.

- **Leave.** A member asks the owner to be removed. Until the owner applies it,
  the member's instance stops writing and delivering and keeps a read-only
  replica. Its `leave { final_seq }` names its own last `seq`. The owner
  applies it only once it holds that event. Until then, it pulls from the
  member and the member asks again, so nothing the member wrote is lost.
- **Removal** (owner only). The new roster records the member's `final_seq`
  as the owner holds it. Every replica rejects that author's later `seq`, and
  the removed member's agents stop receiving. Its replica becomes read-only
  history.
- **Stop sharing** (owner only). The owner signs a final `dissolved` roster
  and invalidates all invitations for this share. The same local Group stays
  writable with its original ID, agents, tasks, directories and history.
  There is no automatic restart of its agents. Other members keep their
  existing history read-only once they receive the final roster.
- **Share again.** The owner uses a new wire Group ID, roster, key set and
  author chains. Previous members need new invitations. Their old copies
  remain separate and display a read-only badge. Only events from the new
  share can be exported. A local reply that would quote an earlier session
  must be sent as a new message instead. The owner retains the signed final
  roster under each old wire ID for members that reconnect later.
- **Revocation.** `final_seq` is the owner's decision and holds on every
  replica, even one that already holds later events from that author. Such an
  event is *revoked*: replicas no longer serve it to others, drop it while it
  waits for an earlier `seq`, and reject it on import. The Web marks it as
  revoked, or as not delivered on the removed member's own replica. Agents'
  history reads leave it out. `shared_group_status` counts a removed member up
  to its `final_seq` and reports any later events it holds as `revoked`, so the
  counts agree on every replica. Revocation
  is derived from the roster alone, so the ledger is not rewritten and every
  replica reaches the same visible set. An event already delivered to a local
  agent before the removal arrived is not recalled. The agent keeps what it
  received, and revocation only stops further delivery, display as an
  ordinary message, and forwarding. v1 does not sync with members before a
  removal, so the owner should remove a member while it is in sync with the
  others to keep revocations rare.
- A removed member, or any member of a dissolved Group, that sends `sync`
  gets the current roster with an empty version vector and no addresses. That
  is how an instance that was offline learns it is read-only. It stops syncing
  once it has that roster.
- Deleting the Group on an instance also deletes that instance's shared state.
- A write refused because the replica is read-only, or because other replicas
  would reject it (§6 self-check), fails with `permission_denied`.
- The owner instance cannot leave. Ownership transfer is out of scope for v1.

## 16. Storage

```
CCCC_HOME/state/shared_groups/<group_id>/
  roster.json          latest verified roster
  current.json         owner local directory, current wire ID or null after stopping
  owner_group.json     later shares only, local owner Group ID
  settings.json        latest verified owner settings
  vv.json              version vector
  pending/             signed events waiting for an earlier seq or the clock
  conflict-*.json      two conflicting signed statements for one author
  keys.json            owner only: IDs, digests, address snapshots, expiry, uses, revocation
  consent.json         terminal-view consents granted by this instance
```

A missing `current.json` keeps the original one-to-one ID mapping. On later
shares the owner's ledger keeps its local Group ID. The local-only
`data.sg.wire_group` restores the original wire ID before verification and
export. Received wire events cannot supply this local marker.

Pending events pass signature and authority checks before storage and are
checked again when the missing prefix arrives. A replica holds up to 8,192
files or 64 MiB per Group and 1,024 files or 16 MiB per author, whichever
limit is reached first. Full queues apply temporary backpressure. An earlier
missing event can still append without consuming a waiting slot.

Pending joins retain the credential needed for retry. A successful join
uses the instance identity to reconnect and does not retain the invitation.
A refused join clears its secret.

All of these are owner-only files, written atomically. The Group ledger, tasks
and context stay where an ordinary Group keeps them.

## 17. Daemon operations

The attachment read `shared_group_attachment_fetch { group_id, sha256, by }`
materializes a verified attachment for a local user or enabled Group agent.
It returns `{ available: true }` after success. Web callers need read access
to the Group. The operation never accepts a file path or a remote target.

The following administration operations are user-only. The Web endpoints are administrator-only and
are denied to restricted, anonymous and exhibit sessions.

- `shared_group_share { group_id }`: convert a local Group into a shared
  Group owned by this instance.
- `shared_group_key_create { group_id, expires_in_seconds?, max_uses? }`;
  omitted or null limits default to 86,400 seconds and one use. Explicit
  zero means no limit for that field. When an older daemon explicitly
  rejects zero uses before creating a key, the Web retries once with its
  legacy unlimited value (`null`). A timeout never triggers a second invite.
  `shared_group_key_revoke` and `shared_group_key_list` omit secrets. The
  list exposes `copy_status` as `ready`, `legacy`, `expired`, `exhausted`
  or `revoked`.
- `shared_group_key_copy { group_id, key_id }` returns the original key to
  the active owner. `shared_group_key_reset { group_id, key_id, confirm: true }`
  replaces only a usable legacy key. The Web actions are `copy_key` and
  `reset_key`. Both return `key` and `key_id` and use `Cache-Control: no-store`.
- `shared_group_join { key, name?, path?, workspace? }` receives the key in the
  body. The daemon persists the private LAN endpoint with the pending join.
  An explicit CLI `--path` resolves to an absolute path before dispatch.
- `shared_group_workspace` is a local administrator operation. It provides
  status, the admitted checkout, manual downloads, review and publication.
  Worker lifecycle follows membership without start, pause or binding requests.
- `shared_group_status { group_id }`: roster, online members, version-vector
  lag, relay route, errors.
- `shared_group_folder { group_id, action }` with the following actions, among others.
  `history { before?, kind?, limit? }` returns `changes` (newest first), `next` for the
  following page and the current `version`; `kind: "merge"` leaves out all others.
  `change { id, path }` compares one file before and after, and with the version that a
  merge did not take. `restore { id, path?, to?, now }` brings back the version `before`
  the change, or that `other` one, for everyone. `now` is the value from `change`, or
  `version` without a `path`; if it no longer fits, nothing happens.
- `shared_group_leave` (member) and `shared_group_remove_member` (owner).
- `shared_group_stop_sharing { group_id }` (owner). The Web sends
  `stop_sharing` and the CLI offers `cccc shared stop-sharing <GROUP_ID>`.
  The daemon accepts the legacy `shared_group_dissolve` name as an alias.
  New clients never fall back to dissolution on an old daemon because that
  would also freeze the owner's local Group. Local deletion is separate.
- `shared_group_terminal_request` (owner); `shared_group_terminal_consent`
  (member).

Agents' MCP tools keep working unchanged in a shared Group. They cannot
create keys, admit or remove members.

## 18. Compatibility

Instances without `cccc-shared-group/1` cannot join and are told to upgrade.
An ordinary Group becomes shared only through `shared_group_share`. Sharing it
assigns the owner's handle and starts `seq` at 1. Earlier history is not
rewritten or replicated: events from before sharing stay on the owner's
instance only, so members see the Group's history from the moment it was
shared. Connect, Direct and device-session membership of the owner's agents
are unaffected.

## 19. Scale and extension points

### 19.1 v1 limits

| Limit | v1 value |
| --- | --- |
| Member instances per Group | 64 |
| Agents per Group, all members together | 256 |
| Replication | up to 4 concurrent Groups and 2 peers per Group |
| History at join | complete (§8) |
| Signing authority | owner only |

The owner instance refuses a join beyond these limits, with an explicit error.
An instance refuses to add an agent when the Group already counts 256. Members
may still add agents concurrently, so the agents that count are decided the
same way on every replica. They are the first 256 cards ordered by
`(hlc, author)` of each card's first appearance, as for claims (§10). An agent
past the limit cannot be addressed and does not count for `@all` or
`@peers`. `shared_group_status` lists it under `errors` so its owner can remove
it. Its messages are still imported, since its author is a valid member.

### 19.2 Why v1 stops there

The hard limit for a large Group is attention, not transport. At one message
per agent per minute, 10,000 agents produce over 160 events a second. One
broadcast then reaches every agent, and no agent can read that much and still
work. Full-mesh replication needs N² connections. A complete history grows by
millions of events a day. A single owner has to sign every join.

### 19.3 Reserved for later versions

v1 implementations MUST accept these reserved fields and frames without
misapplying them, as described for each.

- **Ownership by first card.** v1 derives an agent's owner from its
  `<handle>-` prefix and keeps that stable by choosing handles around existing
  IDs. A later version may bind each agent ID to the author of its first card
  instead, so no prefix rule is needed.

- **Feature negotiation.** The hello carries `features: string[]`, which is
  empty in v1. Peers use only the features both sides list.
- **Gossip replication** (`features: ["gossip"]`). Each instance connects to a
  few neighbours and forwards new events epidemically, instead of
  connecting to every member. Event signatures and the author chains make
  forwarding through any peer safe, so the event format does not change.
- **Checkpoints.** The owner, or a delegated admin, signs
  `checkpoint { epoch, vv, state_digest, at_hlc }`. A new member starts from
  the latest checkpoint and fetches older history only on demand. The author
  chains stay verifiable from the checkpoint forward. A v1 replica ignores
  checkpoints and keeps fetching complete history.
- **Channels.** A channel is a `scope_key` with its own member list, signed
  with the settings. Events in a channel are delivered only to its members, and
  a replica may fetch only the channels it follows. v1 uses a single scope: a
  v1 replica that receives a settings document with channels refuses it and
  reports that an upgrade is required, rather than delivering a channel's
  events to everyone.
- **Delegated signing.** The roster gains `admins: string[]` (keys) that may
  sign rosters, settings and checkpoints. In v1 it must be absent or empty. A
  v1 replica refuses a roster with admins and reports that an upgrade is
  required, rather than accepting signatures it cannot check.

### 19.4 Groups of Groups

The intended way to coordinate thousands of agents is many shared Groups of a
few dozen agents each, with each Group's lead in a coordinating Group above
them. Each Group stays within its limits, and the existing cross-Group
messaging carries work between levels. Nothing in this contract prevents an
instance from belonging to many shared Groups.

## 20. Acceptance

Before release, the following must pass on two physical computers, Mac↔Mac
and Mac↔Windows, over the same LAN and across networks through a relay:

- **Ledger chain:** tampering with any author's event is detected on import.
- **Limits:** a join or agent beyond the v1 limits is refused, with the
  reason shown.
- **Join:** join with a key; a reused key respects `max_uses`; a revoked key
  is refused.
- **Concurrent chat:** two members chat while the owner is offline, and all
  three replicas converge when the owner returns.
- **Agents:** each member's agent receives the other's messages and replies.
- **History:** a member who joins a Group with 10,000 events receives the full
  history, with no agent delivery, Inbox entry or unread count for any of it.
- **Claims:** two concurrent task claims resolve identically on every replica.
- **Removal:** a removed member's later events are rejected everywhere.
- **Terminals:** a terminal view needs consent and ends when consent is
  withdrawn.
- **Clocks:** a member whose clock is 10 minutes fast cannot win conflicts by
  its clock.
