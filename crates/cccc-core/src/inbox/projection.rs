use super::deliveries::{DeliveryState, PendingFilter};
use super::notices::NoticeState;
use super::*;
use crate::ledger::snapshot::{Location, Snapshot, Source};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const PAGE_SIZE: usize = 1000;
const CACHE_GROUPS: usize = 32;

#[derive(Clone)]
struct MailRef {
    id: String,
    ts: String,
    location: Location,
}
#[derive(Default)]
struct Mailbox {
    page: VecDeque<MailRef>,
    count: usize,
}
struct Projection {
    group: GroupDoc,
    routing: Value,
    cursors: BTreeMap<String, String>,
    sources: Vec<Source>,
    offsets: Vec<u64>,
    boxes: BTreeMap<String, Mailbox>,
    tracking: Option<Tracking>,
}

/// Only reminder and delivery queries need to resolve historical references.
#[derive(Default)]
struct Tracking {
    notices: NoticeState,
    deliveries: DeliveryState,
}

impl Tracking {
    fn can_append(&self, event: &Event) -> bool {
        self.notices.can_append(event) && self.deliveries.can_append(event)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    Mailboxes,
    Full,
}

#[derive(Default)]
struct Slot {
    projection: Mutex<Option<Projection>>,
    cursor_epoch: AtomicU64,
}
type Entry = Arc<Slot>;
#[derive(Default)]
struct Cache {
    entries: VecDeque<(PathBuf, Entry)>,
}
fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}
fn entry(path: &Path) -> Entry {
    let mut cache = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(position) = cache.entries.iter().position(|(key, _)| key == path) {
        let pair = cache.entries.remove(position).expect("entry position");
        let entry = pair.1.clone();
        cache.entries.push_back(pair);
        return entry;
    }
    let entry = Arc::new(Slot::default());
    cache.entries.push_back((path.to_owned(), entry.clone()));
    while cache.entries.len() > CACHE_GROUPS {
        cache.entries.pop_front();
    }
    entry
}
fn cached(path: &Path) -> Option<Entry> {
    cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entries
        .iter()
        .find(|(key, _)| key == path)
        .map(|(_, entry)| entry.clone())
}
fn routing(group: &GroupDoc) -> Value {
    json!((
        super::joined_ms(group),
        super::shared_handle(group),
        group
            .actors
            .iter()
            .map(|actor| (
                &actor.id,
                &actor.created_at,
                effective_role(group, &actor.id),
                &actor.internal_kind
            ))
            .collect::<Vec<_>>(),
        crate::automation::delivery_timing_value(group, "mail_notice_repeat_seconds", 0),
    ))
}
impl Projection {
    fn build(
        group: &GroupDoc,
        state: &InboxState,
        snapshot: &Snapshot,
        actor_ids: &[String],
        full: bool,
    ) -> io::Result<Self> {
        let mut result = Self {
            group: group.clone(),
            routing: routing(group),
            cursors: state.cursors.clone(),
            sources: snapshot.sources.clone(),
            offsets: Vec::new(),
            boxes: BTreeMap::new(),
            tracking: full.then(Tracking::default),
        };
        for actor in &group.actors {
            result.boxes.entry(actor.id.clone()).or_default();
        }
        for actor in actor_ids {
            result.boxes.entry(actor.clone()).or_default();
        }
        if let Some(tracking) = &mut result.tracking {
            for cursor in state.cursors.values() {
                tracking.notices.remember_cursor(cursor);
            }
            // Discover historical references before reducing their source records.
            // Both passes use the same identities and byte bounds, with no writer
            // lock. Only the rotating active file needs a pinned descriptor.
            let mut position = 0;
            snapshot.visit(&[], |event, _| {
                tracking.notices.remember_references(&event);
                tracking.deliveries.remember_references(&event);
                tracking.deliveries.foreman_tenures.note(&event, position);
                position += 1;
                ControlFlow::Continue(())
            })?;
        }
        result.offsets = snapshot.visit(&[], |event, location| {
            result.note(&event, location);
            ControlFlow::Continue(())
        })?;
        Ok(result)
    }
    fn note(&mut self, event: &Event, location: Location) {
        for (actor, mailbox) in &mut self.boxes {
            if actor_add_id(event) == Some(actor.as_str())
                || self.cursors.get(actor) == Some(&event.id)
            {
                mailbox.page.clear();
                mailbox.count = 0;
            } else if is_mail_for_actor(&self.group, event, actor) {
                // An overflowing page must not append a new tail ahead of its
                // omitted older Mail. Refill those references after consumption.
                if mailbox.count == mailbox.page.len() && mailbox.page.len() < PAGE_SIZE {
                    mailbox.page.push_back(MailRef {
                        id: event.id.clone(),
                        ts: event.ts.clone(),
                        location,
                    });
                }
                mailbox.count += 1;
            }
        }
        if let Some(tracking) = &mut self.tracking {
            tracking.notices.note(&self.group, event);
            tracking.deliveries.note(&self.group, event, location);
        }
    }
    fn move_cursors(&mut self, state: &InboxState, snapshot: &Snapshot) -> io::Result<bool> {
        for (actor, mailbox) in &mut self.boxes {
            let next = state.cursors.get(actor);
            if self.cursors.get(actor) == next {
                continue;
            }
            let Some(position) =
                next.and_then(|id| mailbox.page.iter().position(|mail| &mail.id == id))
            else {
                return Ok(false);
            };
            let refill_after = mailbox.page.back().map(|mail| mail.location);
            for _ in 0..=position {
                mailbox.page.pop_front();
            }
            mailbox.count -= position + 1;
            if mailbox.page.len() < mailbox.count
                && let Some(after) = refill_after
            {
                let mut offsets = vec![u64::MAX; snapshot.sources.len()];
                offsets[after.source] = after.end;
                for offset in &mut offsets[after.source + 1..] {
                    *offset = 0;
                }
                snapshot.visit(&offsets, |event, location| {
                    if is_mail_for_actor(&self.group, &event, actor) {
                        mailbox.page.push_back(MailRef {
                            id: event.id,
                            ts: event.ts,
                            location,
                        });
                    }
                    if mailbox.page.len() >= PAGE_SIZE.min(mailbox.count) {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                })?;
            }
        }
        self.cursors = state.cursors.clone();
        Ok(true)
    }
}

// The query mutex serializes cache publication, never append. Snapshot identity
// includes source order and inode; growth is decoded from committed offsets.
#[derive(Clone, Copy)]
enum CursorPolicy {
    Effective,
    Summary,
}

impl CursorPolicy {
    fn load(self, home: &HomeLayout, group_id: &str) -> io::Result<InboxState> {
        match self {
            Self::Effective => load(home, group_id),
            Self::Summary => load_raw(home, group_id),
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_REBUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn with_projection<T>(
    home: &HomeLayout,
    group: &GroupDoc,
    actor_ids: &[String],
    state: &InboxState,
    mut inspect: impl FnMut(&mut Projection, &Snapshot) -> io::Result<T>,
) -> io::Result<T> {
    with_projection_policy(
        home,
        group,
        actor_ids,
        state,
        CursorPolicy::Effective,
        Detail::Full,
        |projection, snapshot, _| inspect(projection, snapshot),
    )
}

// Only this adapter exposes reminder and delivery state. A tool's earlier
// mailbox-only read in the same process cannot satisfy a tracking query.
fn with_tracking<T>(
    home: &HomeLayout,
    group: &GroupDoc,
    policy: CursorPolicy,
    mut inspect: impl FnMut(&mut Tracking, &Snapshot, &BTreeMap<String, String>) -> io::Result<T>,
) -> io::Result<T> {
    let state = policy.load(home, &group.group_id)?;
    with_projection_policy(
        home,
        group,
        &[],
        &state,
        policy,
        Detail::Full,
        |projection, snapshot, current| {
            let tracking = projection.tracking.as_mut().expect("full projection");
            inspect(tracking, snapshot, &current.cursors)
        },
    )
}

fn with_projection_policy<T>(
    home: &HomeLayout,
    group: &GroupDoc,
    actor_ids: &[String],
    state: &InboxState,
    cursor_policy: CursorPolicy,
    detail: Detail,
    mut inspect: impl FnMut(&mut Projection, &Snapshot, &InboxState) -> io::Result<T>,
) -> io::Result<T> {
    let path = GroupStore::new(home.clone())?.ledger_path(&group.group_id)?;
    let entry = entry(&path);
    let mut guard = entry
        .projection
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // An embedded MCP server and the daemon can share this slot. Never
    // downgrade a full projection, including on rotation or a publication retry.
    let full = detail == Detail::Full || guard.as_ref().is_some_and(|p| p.tracking.is_some());
    let mut state = state.clone();
    loop {
        let cursor_epoch = entry.cursor_epoch.load(Ordering::Acquire);
        let snapshot = Snapshot::open(&path)?;
        let result = (|| -> io::Result<T> {
            let rebuild = match guard.as_mut() {
                Some(projection)
                    if (!full || projection.tracking.is_some())
                        && projection.routing == routing(group)
                        && actor_ids.iter().all(|id| projection.boxes.contains_key(id))
                        && snapshot.extends(&projection.sources) =>
                {
                    let mut unknown = false;
                    if let Some(tracking) = &projection.tracking {
                        snapshot.visit(&projection.offsets, |event, _| {
                            unknown |= !tracking.can_append(&event);
                            ControlFlow::Continue(())
                        })?;
                    }
                    // Summary filtering uses captured durable cursors and read
                    // facts, without rewinding another reader's mailbox cache.
                    if unknown
                        || (matches!(cursor_policy, CursorPolicy::Effective)
                            && !projection.move_cursors(&state, &snapshot)?)
                    {
                        true
                    } else {
                        let old_offsets = projection.offsets.clone();
                        projection.offsets = snapshot.visit(&old_offsets, |event, location| {
                            projection.note(&event, location);
                            ControlFlow::Continue(())
                        })?;
                        projection.sources = snapshot.sources.clone();
                        false
                    }
                }
                _ => true,
            };
            if rebuild {
                #[cfg(test)]
                TEST_REBUILDS.with(|count| count.set(count.get().saturating_add(1)));
                *guard = Some(Projection::build(
                    group, &state, &snapshot, actor_ids, full,
                )?);
            }
            inspect(
                guard.as_mut().expect("projection initialized"),
                &snapshot,
                &state,
            )
        })();
        if result.is_err() {
            // A failed suffix read/refill may have reduced only a prefix.
            // Never retry it into the same partially advanced cache.
            *guard = None;
        }
        // Validate after page decoding as well: archives open on demand and
        // may have been replaced since capture. Read-only inspection can retry
        // when a sealed source, the captured active prefix or a cursor changed;
        // stable read errors escape. Ordinary appends leave that prefix valid
        // and must not starve publication. A missed try_lock callback merges
        // by byte offset on the next query.
        let current = Snapshot::open(&path)?;
        let current_state = cursor_policy.load(home, &group.group_id)?;
        if !current.extends(&snapshot.sources)
            || current_state.cursors != state.cursors
            || entry.cursor_epoch.load(Ordering::Acquire) != cursor_epoch
        {
            state = current_state;
            continue;
        }
        return result;
    }
}

pub(super) fn pages(
    home: &HomeLayout,
    group: &GroupDoc,
    actor_ids: &[String],
    state: &InboxState,
    limit: usize,
) -> io::Result<BTreeMap<String, Vec<Event>>> {
    with_projection(home, group, actor_ids, state, |projection, snapshot| {
        let mut locations = Vec::new();
        let batches: Vec<_> = actor_ids
            .iter()
            .map(|actor| {
                let start = locations.len();
                locations.extend(
                    projection.boxes[actor]
                        .page
                        .iter()
                        .take(limit.min(PAGE_SIZE))
                        .map(|mail| mail.location),
                );
                (actor.clone(), locations.len() - start)
            })
            .collect();
        let mut messages = snapshot.events(&locations)?.into_iter();
        Ok(batches
            .into_iter()
            .map(|(actor, count)| (actor, messages.by_ref().take(count).collect()))
            .collect())
    })
}
pub(super) fn counts(
    home: &HomeLayout,
    group: &GroupDoc,
    actor_ids: &[String],
    limit: usize,
) -> io::Result<BTreeMap<String, usize>> {
    let state = load(home, &group.group_id)?;
    with_projection(home, group, actor_ids, &state, |projection, _| {
        Ok(actor_ids
            .iter()
            .map(|actor| {
                (
                    actor.clone(),
                    projection.boxes[actor].count.min(limit.min(PAGE_SIZE)),
                )
            })
            .collect())
    })
}

/// Recipient facts for one rendered batch, from the same snapshot as its Mail count.
#[derive(Default)]
pub struct DeliveryContext<'a> {
    pub pending_mail: usize,
    pub closed_replies: std::collections::HashSet<&'a str>,
}

pub fn delivery_context<'a>(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    events: &'a [Event],
) -> io::Result<DeliveryContext<'a>> {
    if !events.iter().any(|event| {
        event.kind == "chat.message"
            && matches!(
                event.data.get("message_mode").and_then(Value::as_str),
                Some("send" | "request_reply")
            )
    }) {
        return Ok(DeliveryContext::default());
    }
    let state = load(home, &group.group_id)?;
    with_projection(home, group, &[actor.to_owned()], &state, |projection, _| {
        let notices = &projection
            .tracking
            .as_ref()
            .expect("full projection")
            .notices;
        let closed_replies = events
            .iter()
            .filter(|event| {
                event.kind == "chat.message"
                    && event.data.get("message_mode").and_then(Value::as_str)
                        == Some("request_reply")
                    && notices.reply_closed(actor, &event.id)
                    && is_for_actor(group, event, actor)
            })
            .map(|event| event.id.as_str())
            .collect();
        Ok(DeliveryContext {
            pending_mail: projection.boxes[actor].count,
            closed_replies,
        })
    })
}

pub(super) fn pending(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    state: &InboxState,
    detail: Detail,
) -> io::Result<Option<(usize, String)>> {
    with_projection_policy(
        home,
        group,
        &[actor.to_owned()],
        state,
        CursorPolicy::Effective,
        detail,
        |projection, _, _| {
            let mailbox = &projection.boxes[actor];
            Ok(mailbox
                .page
                .front()
                .map(|mail| (mailbox.count, mail.ts.clone())))
        },
    )
}
pub(super) fn overdue_summary(
    home: &HomeLayout,
    group: &GroupDoc,
    cutoff: DateTime<Utc>,
) -> io::Result<(DateTime<Utc>, Vec<OverdueMailSummary>)> {
    with_tracking(
        home,
        group,
        CursorPolicy::Summary,
        |tracking, _, cursors| {
            // Sample after loading/replaying the captured prefix, including on a
            // publication retry. Cold-load time must not make newly loaded Mail
            // appear to have a future timestamp relative to this observation.
            let observed_at = Utc::now();
            let actors = tracking
                .notices
                .overdue_summary(group, cursors, cutoff, observed_at);
            Ok((observed_at, actors))
        },
    )
}

pub(crate) fn due(
    home: &HomeLayout,
    group: &GroupDoc,
    eligible: &[&cccc_contracts::Actor],
    mail_delays: crate::automation::MailDelays<'_>,
    reply_after: i64,
) -> io::Result<Vec<Event>> {
    with_tracking(
        home,
        group,
        CursorPolicy::Effective,
        |tracking, _, cursors| {
            Ok(tracking
                .notices
                .due(group, eligible, cursors, &mail_delays, reply_after))
        },
    )
}
pub(crate) fn still_awaited(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    ids: &[String],
) -> io::Result<std::collections::HashSet<String>> {
    with_tracking(
        home,
        group,
        CursorPolicy::Effective,
        |tracking, _, cursors| {
            Ok(tracking
                .notices
                .still_awaited(actor, ids, cursors.get(actor)))
        },
    )
}

pub(super) fn pending_deliveries(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    limit: usize,
    filter: PendingFilter,
    bounds: Option<(&str, &str)>,
) -> io::Result<Vec<Event>> {
    with_tracking(
        home,
        group,
        CursorPolicy::Effective,
        |tracking, snapshot, _| {
            let deliveries = &tracking.deliveries;
            let mut range = 0..=usize::MAX;
            if let Some((first, last)) = bounds {
                let mut start = deliveries.source_position(first);
                let mut end = deliveries.source_position(last);
                // A change of roles can remove an endpoint from the audience projection.
                // Its position in the ledger still bounds the other messages in this gap.
                if start.is_none() || end.is_none() {
                    let mut position = 0;
                    snapshot.visit(&[], |event, _| {
                        if event.id == first {
                            start = Some(position);
                        }
                        if event.id == last {
                            end = Some(position);
                        }
                        position += 1;
                        if start.is_some() && end.is_some() {
                            ControlFlow::Break(())
                        } else {
                            ControlFlow::Continue(())
                        }
                    })?;
                }
                range = match (start, end) {
                    (Some(start), Some(end)) if start <= end => start..=end,
                    _ => {
                        tracing::warn!(group_id = %group.group_id, %actor, %first, %last,
                        "delivery range unavailable; checking all eligible sources for this member");
                        0..=usize::MAX
                    }
                };
            }
            snapshot.events(&deliveries.pending(group, actor, limit, filter, range))
        },
    )
}
pub(super) fn delivery_retry_closed(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    source: &str,
) -> io::Result<bool> {
    with_tracking(home, group, CursorPolicy::Effective, |tracking, _, _| {
        Ok(tracking.deliveries.retry_closed(actor, source))
    })
}
pub(super) fn delivery_is_unsubmitted(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    source: &str,
) -> io::Result<bool> {
    with_tracking(home, group, CursorPolicy::Effective, |tracking, _, _| {
        Ok(tracking.deliveries.is_unsubmitted(actor, source))
    })
}
pub(super) fn delivery_states(
    home: &HomeLayout,
    group: &GroupDoc,
    actors: &[String],
    source: &str,
) -> io::Result<HashMap<String, (String, String)>> {
    with_tracking(home, group, CursorPolicy::Effective, |tracking, _, _| {
        Ok(actors
            .iter()
            .filter_map(|actor| {
                tracking
                    .deliveries
                    .latest(actor, source)
                    .map(|state| (actor.clone(), state))
            })
            .collect())
    })
}

pub(super) fn foreman_delivery_closed_elsewhere(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    source: &str,
) -> io::Result<bool> {
    with_tracking(home, group, CursorPolicy::Effective, |tracking, _, _| {
        Ok(tracking.deliveries.foreman_closed_elsewhere(actor, source))
    })
}

pub(super) fn latest_delivery_receipt(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
    source: &str,
) -> io::Result<Option<Event>> {
    with_tracking(
        home,
        group,
        CursorPolicy::Effective,
        |tracking, snapshot, _| {
            let Some(location) = tracking.deliveries.latest_location(actor, source) else {
                return Ok(None);
            };
            Ok(snapshot.events(&[location])?.pop())
        },
    )
}

// Called only after releasing the ledger writer lock. Never wait for a cold
// replay or page decoding: a missed callback is recovered from source offsets
// on the next query. Exact commit offsets make delayed callbacks idempotent.
pub(crate) fn note_append(path: &Path, event: &Event, source: Source, start: u64, end: u64) {
    let Some(entry) = cached(path) else {
        return;
    };
    let Ok(mut guard) = entry.projection.try_lock() else {
        return;
    };
    let Some(projection) = guard.as_mut() else {
        return;
    };
    let Some(index) = projection
        .sources
        .iter()
        .position(|token| token.path == path)
    else {
        return;
    };
    let previous = &projection.sources[index];
    if previous.identity != source.identity {
        return;
    }
    if projection.offsets[index] >= end {
        return;
    }
    if projection.offsets[index] != start
        || projection
            .tracking
            .as_ref()
            .is_some_and(|t| !t.can_append(event))
    {
        return;
    }
    projection.note(
        event,
        Location {
            source: index,
            offset: start,
            end,
        },
    );
    projection.sources[index] = source;
    projection.offsets[index] = end;
}

// Cursor writes notify only after persistence succeeded (including recovery).
// Readers reload the durable cursor before publication, then refill omitted
// Mail after the last retained byte offset rather than replaying the prefix.
pub(crate) fn note_cursor(path: &Path) {
    if let Some(entry) = cached(path) {
        entry.cursor_epoch.fetch_add(1, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) fn retained_mail_notice_claims(
    home: &HomeLayout,
    group: &GroupDoc,
) -> io::Result<usize> {
    with_tracking(home, group, CursorPolicy::Effective, |tracking, _, _| {
        Ok(tracking.notices.retained_mail_claims())
    })
}

#[cfg(test)]
pub(crate) fn cached_actor_generation(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &str,
) -> io::Result<Option<String>> {
    let state = load(home, &group.group_id)?;
    with_projection(home, group, &[], &state, |projection, _| {
        Ok(projection
            .group
            .actors
            .iter()
            .find(|a| a.id == actor)
            .map(|a| a.created_at.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn archive_replacement_before_or_after_page_read_retries_publication() {
        for replace_before_read in [true, false] {
            let temp = tempfile::tempdir().expect("fixture");
            let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
            let store = GroupStore::new(home.clone()).expect("store");
            let mut group = store.create("archive replacement", "").expect("group");
            group.actors.push(cccc_contracts::Actor::new("reader"));
            store.save(&group).expect("save");
            let ledger = store.ledger_path(&group.group_id).expect("ledger");
            fs::write(&ledger, b"").expect("active ledger");
            let segments = store
                .state_dir(&group.group_id)
                .expect("state")
                .join("ledger/segments");
            fs::create_dir_all(&segments).expect("segments");
            let archive = segments.join("ledger.000001.jsonl");
            let mut event = Event::new("chat.message", &group.group_id);
            event.by = "user".into();
            event.data = json!({"to":["reader"],"message_mode":"mail","text":"fixed fixture"})
                .as_object()
                .expect("data")
                .clone();
            let bytes = format!("{}\n", serde_json::to_string(&event).expect("event"));
            fs::write(&archive, &bytes).expect("archive");
            let state = load(&home, &group.group_id).expect("state");
            let mut attempts = 0;
            let page = with_projection(
                &home,
                &group,
                &["reader".into()],
                &state,
                |projection, snapshot| {
                    attempts += 1;
                    let replace = || {
                        // A writer replaces a sealed source between capture and
                        // publication. Keep its old inode alive through rename.
                        let _lock = crate::ledger::acquire_writer_lock(&ledger).expect("writer");
                        let old = archive.with_extension("retired");
                        fs::rename(&archive, &old).expect("retire source");
                        fs::write(&archive, &bytes).expect("replacement");
                        fs::remove_file(old).expect("retired source");
                    };
                    if attempts == 1 && replace_before_read {
                        replace();
                    }
                    let locations: Vec<_> = projection.boxes["reader"]
                        .page
                        .iter()
                        .map(|mail| mail.location)
                        .collect();
                    let page = snapshot.events(&locations);
                    if attempts == 1 && !replace_before_read {
                        replace();
                    }
                    page
                },
            )
            .expect("reconciled page");
            assert_eq!(attempts, 2, "publication must retry the changed source");
            assert_eq!(
                page.iter().map(|row| &row.id).collect::<Vec<_>>(),
                [&event.id]
            );
            assert_eq!(
                super::super::list_unread(&home, &group, "reader", 1).expect("warm page")[0].id,
                event.id
            );
        }
    }
}
