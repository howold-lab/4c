//! On-demand transfer from the device that signed a chat message (§14).
//! A digest by itself, or a card signed by a different member, grants no access.
use super::{
    MAX_ATTACHMENT_BYTES, Request, Response, blocking, call, export, key_bytes, load_peers,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_contracts::Event;
use cccc_core::{
    GroupStore, HomeLayout, blobs,
    instance_identity::InstanceIdentity,
    ledger,
    shared_group::{Roster, SgMeta, SharedGroupStore, join_key::validate_group_id},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
};
use tokio::sync::{Mutex, Semaphore};

const CHUNK: usize = 4 * 1024 * 1024;
const UNAVAILABLE: &str = "shared attachment unavailable";
// Keep both directions separate so simultaneous downloads cannot deadlock.
static SEND: Semaphore = Semaphore::const_new(2);
// A stable lane serializes duplicate range and thumbnail requests without
// retaining an unbounded table of user-supplied keys.
static RECEIVE: [Mutex<()>; 2] = [const { Mutex::const_new(()) }; 2];

fn unavailable() -> io::Error {
    io::Error::other(UNAVAILABLE)
}

fn valid_digest(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn size(event: &Event, hash: &str) -> Option<usize> {
    if event.kind != "chat.message"
        || event.by.contains("::")
        || event.by.starts_with("connect:")
        || [
            "src_group_id",
            "dst_group_id",
            "src_instance_id",
            "dst_instance_id",
            "connect_message",
            "endpoint_local",
        ]
        .iter()
        .any(|key| event.data.contains_key(*key))
    {
        return None;
    }
    let files = event.data.get("attachments")?.as_array()?;
    let path = format!("state/blobs/{hash}");
    files.iter().find_map(|file| {
        if file["sha256"] != hash || file["path"] != path {
            return None;
        }
        usize::try_from(file["bytes"].as_u64()?)
            .ok()
            .filter(|n| *n <= MAX_ATTACHMENT_BYTES)
    })
}

fn current(home: &HomeLayout, local: &str) -> io::Result<(SharedGroupStore, Roster, String)> {
    validate_group_id(local)?;
    let store = SharedGroupStore::for_local(home, local)?.ok_or_else(unavailable)?;
    let roster = store.roster()?;
    roster.verify().map_err(|_| unavailable())?;
    let key = InstanceIdentity::load(home)?.public_key_b64;
    let me = roster.member_by_key(&key).ok_or_else(unavailable)?;
    if roster.group_id != store.wire_id()
        || store.local_id()? != local
        || store.read_only(&roster, Some(me))
    {
        return Err(unavailable());
    }
    let author = me.handle.clone();
    Ok((store, roster, author))
}

// Only the standard content-addressed location is eligible, including when
// the Web's local lookup failed because a directory or file was redirected.
fn location(home: &HomeLayout, local: &str, hash: &str) -> io::Result<PathBuf> {
    let state = home
        .root()
        .canonicalize()?
        .join("groups")
        .join(local)
        .join("state");
    if state.canonicalize()? != state {
        return Err(unavailable());
    }
    let dir = state.join("blobs");
    let path = dir.join(hash);
    for item in [&dir, &path] {
        match item.symlink_metadata() {
            Ok(meta) if meta.is_symlink() || item.canonicalize()? != *item => {
                return Err(unavailable());
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(path)
}

// Both the requester and the author verify the exact signed ledger entry.
// A later exportable event must not fill the slot of a missing one.
fn verified_length(
    home: &HomeLayout,
    wire: &str,
    author: &str,
    seq: u64,
    id: &str,
    hash: &str,
) -> io::Result<usize> {
    let event = export(home, wire, author, seq, 1)?
        .pop()
        .ok_or_else(unavailable)?;
    if event.id != id || SgMeta::of(&event).is_none_or(|m| m.seq != seq || m.author != author) {
        return Err(unavailable());
    }
    size(&event, hash).ok_or_else(unavailable)
}

/// Runs on the inbound blocking worker. Authorize every chunk independently.
pub(super) fn serve(
    home: &HomeLayout,
    peer: &str,
    wire: &str,
    id: &str,
    seq: u64,
    hash: &str,
    offset: usize,
) -> io::Result<Response> {
    let _permit = SEND.try_acquire().map_err(|_| unavailable())?;
    validate_group_id(wire)?;
    if !valid_digest(hash)
        || seq == 0
        || offset >= MAX_ATTACHMENT_BYTES
        || !offset.is_multiple_of(CHUNK)
    {
        return Err(unavailable());
    }
    let local = SharedGroupStore::new(home, wire)?.local_id()?;
    let (store, roster, author) = current(home, &local)?;
    let state = store.state()?;
    if wire != store.wire_id()
        || seq > state.head(&author).seq
        || !roster.active().any(|m| m.key == peer && m.handle != author)
        || state.conflicts.contains_key(&author)
    {
        return Err(unavailable());
    }
    let length = verified_length(home, wire, &author, seq, id, hash)?;
    if offset != 0 && offset >= length {
        return Err(unavailable());
    }
    let path = blobs::resolve(home, &local, hash)?;
    if path != location(home, &local, hash)? {
        return Err(unavailable());
    }
    // Verify the exact bytes being returned, not a separate read of a mutable file.
    let mut data = Vec::with_capacity(length);
    fs::File::open(path)?
        .take(length as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() != length || format!("{:x}", Sha256::digest(&data)) != hash {
        return Err(unavailable());
    }
    Ok(Response::Attachment {
        offset,
        data: STANDARD.encode(&data[offset..length.min(offset + CHUNK)]),
    })
}

#[derive(PartialEq)]
struct Source {
    wire: String,
    author: String,
    author_key: [u8; 32],
    id: String,
    seq: u64,
    length: usize,
}

fn source(home: &HomeLayout, local: &str, hash: &str) -> io::Result<Source> {
    let (store, roster, me) = current(home, local)?;
    let state = store.state()?;
    let path = GroupStore::new(home.clone())?.ledger_path(local)?;
    let item = ledger::inspect(&path, |events, _| {
        events.iter().rev().find_map(|event| {
            let length = size(event, hash)?;
            let meta = SgMeta::of(event)?;
            let sender = roster.member(&meta.author)?;
            if meta.wire_group.as_deref().unwrap_or(&event.group_id) != store.wire_id()
                || meta.author == me
                || sender.removed.is_some()
                || state.conflicts.contains_key(&meta.author)
                || meta.seq == 0
                || meta.seq > state.head(&meta.author).seq
            {
                return None;
            }
            Some(Source {
                wire: roster.group_id.clone(),
                author: meta.author,
                author_key: key_bytes(&sender.key)?,
                id: event.id.clone(),
                seq: meta.seq,
                length,
            })
        })
    })?
    .ok_or_else(unavailable)?;
    if verified_length(home, &item.wire, &item.author, item.seq, &item.id, hash)? != item.length {
        return Err(unavailable());
    }
    Ok(item)
}

/// Fetch into the local Group only after an authenticated, complete transfer.
/// An older or offline peer can fail this operation without affecting sync.
pub async fn fetch_attachment(
    home: &HomeLayout,
    group_id: &str,
    sha256: &str,
) -> Result<(), String> {
    if !valid_digest(sha256) {
        return Err(UNAVAILABLE.into());
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(45),
        download(home, group_id, sha256),
    )
    .await
    .map_err(|_| UNAVAILABLE.to_owned())?
    .map_err(|_| UNAVAILABLE.to_owned())
}

async fn download(home: &HomeLayout, group_id: &str, sha256: &str) -> io::Result<()> {
    let _lane = RECEIVE[sha256.as_bytes()[0] as usize % RECEIVE.len()]
        .lock()
        .await;
    let (root, local, hash) = (home.clone(), group_id.to_owned(), sha256.to_owned());
    let prepared = blocking(move || {
        let item = source(&root, &local, &hash)?;
        let path = location(&root, &local, &hash)?;
        if path.try_exists()? {
            if blobs::resolve(&root, &local, &hash)? == path
                && blobs::digest_file(&path)? == (hash, item.length as u64)
            {
                return Ok(None);
            }
            return Err(unavailable());
        }
        let addresses = load_peers(&root, &item.wire)
            .addresses
            .remove(&item.author)
            .unwrap_or_default();
        Ok(Some((
            item,
            addresses,
            blobs::BlobUpload::new(&root, &local)?,
        )))
    })
    .await?;
    let Some((item, addresses, mut upload)) = prepared else {
        return Ok(());
    };
    // Even an empty attachment requires confirmation by the author.
    loop {
        let offset = upload.bytes();
        let request = Request::Attachment {
            group_id: item.wire.clone(),
            event_id: item.id.clone(),
            seq: item.seq,
            sha256: sha256.to_owned(),
            offset,
        };
        let Ok(Response::Attachment {
            offset: returned,
            data,
        }) = call(home, item.author_key, &addresses, &request).await
        else {
            return Err(unavailable());
        };
        let expected = CHUNK.min(item.length - offset);
        if returned != offset || data.len() != expected.div_ceil(3) * 4 {
            return Err(unavailable());
        }
        upload = blocking(move || {
            let bytes = STANDARD.decode(data).map_err(|_| unavailable())?;
            if bytes.len() != expected {
                return Err(unavailable());
            }
            upload.write_chunk(&bytes)?;
            Ok(upload)
        })
        .await?;
        if upload.bytes() == item.length {
            break;
        }
    }
    let (root, local, hash) = (home.clone(), group_id.to_owned(), sha256.to_owned());
    blocking(move || {
        if upload.digest() != hash || source(&root, &local, &hash)? != item {
            return Err(unavailable());
        }
        let path = location(&root, &local, &hash)?;
        upload.finish()?;
        if blobs::resolve(&root, &local, &hash)? != path
            || blobs::digest_file(&path)? != (hash, item.length as u64)
        {
            return Err(unavailable());
        }
        Ok(())
    })
    .await
}
