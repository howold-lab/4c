//! Signed save-record creation, canonical header hashing, and roster/cutoff verification.
use super::types::{
    EquivocationProof, MERGE_ALGO_V1, RECORD_FORMAT_V1, RecordHeader, SaveRecord, Tree,
    WorkspaceCutoffs, WorkspaceError, is_sha256_hex, tree_hash, validate_tree,
};
use crate::instance_identity::InstanceIdentity;
use crate::shared_group::{Roster, agent_owner, sha256_hex, verify};

/// Extract the lightweight signed header from a full `SaveRecord`.
#[must_use]
pub fn header_of(record: &SaveRecord) -> RecordHeader {
    RecordHeader {
        v: record.v,
        algo: record.algo,
        group_id: record.group_id.clone(),
        author: record.author.clone(),
        author_key: record.author_key.clone(),
        agent: record.agent.clone(),
        seq: record.seq,
        prev: record.prev.clone(),
        parents: record.parents.clone(),
        tree_hash: record.tree_hash.clone(),
        resolved_conflicts: record.resolved_conflicts.clone(),
        sig: record.sig.clone(),
    }
}

/// Canonical signing bytes for a `RecordHeader` (all header fields except `sig`).
#[must_use]
pub fn header_signing_material(header: &RecordHeader) -> Vec<u8> {
    let payload = serde_json::json!({
        "v": header.v,
        "algo": header.algo,
        "group_id": header.group_id,
        "author": header.author,
        "author_key": header.author_key,
        "agent": header.agent,
        "seq": header.seq,
        "prev": header.prev,
        "parents": header.parents,
        "tree_hash": header.tree_hash,
        "resolved_conflicts": header.resolved_conflicts,
    });
    serde_json::to_vec(&payload).expect("record header JSON always serializes")
}

/// Unique deterministic identifier for a signed `RecordHeader`.
#[must_use]
pub fn header_record_id(header: &RecordHeader) -> String {
    let envelope = serde_json::json!({
        "v": header.v,
        "algo": header.algo,
        "group_id": header.group_id,
        "author": header.author,
        "author_key": header.author_key,
        "agent": header.agent,
        "seq": header.seq,
        "prev": header.prev,
        "parents": header.parents,
        "tree_hash": header.tree_hash,
        "resolved_conflicts": header.resolved_conflicts,
        "sig": header.sig,
    });
    sha256_hex(&serde_json::to_vec(&envelope).expect("record envelope JSON always serializes"))
}

/// Canonical signing bytes for a full `SaveRecord`.
#[must_use]
pub fn signing_material(record: &SaveRecord) -> Vec<u8> {
    header_signing_material(&header_of(record))
}

/// Unique deterministic identifier for a signed `SaveRecord`.
#[must_use]
pub fn record_id(record: &SaveRecord) -> String {
    header_record_id(&header_of(record))
}

/// Parameters required to construct and sign a new local save record.
pub struct SealParams<'a> {
    pub group_id: &'a str,
    pub author: &'a str,
    pub agent: &'a str,
    pub seq: u64,
    pub prev: &'a str,
    pub parents: Vec<String>,
    pub tree: Tree,
    pub resolved_conflicts: Vec<String>,
}

/// Create and Ed25519-sign a canonical save record.
pub fn seal_record(
    identity: &InstanceIdentity,
    params: SealParams<'_>,
) -> Result<SaveRecord, WorkspaceError> {
    validate_tree(&params.tree)?;
    let mut parents = params.parents;
    parents.sort();
    parents.dedup();
    let mut resolved = params.resolved_conflicts;
    resolved.sort();
    resolved.dedup();

    let mut record = SaveRecord {
        v: RECORD_FORMAT_V1,
        algo: MERGE_ALGO_V1,
        group_id: params.group_id.to_owned(),
        author: params.author.to_owned(),
        author_key: identity.public_key_b64.clone(),
        agent: params.agent.to_owned(),
        seq: params.seq,
        prev: params.prev.to_owned(),
        parents,
        tree_hash: tree_hash(&params.tree),
        tree: params.tree,
        resolved_conflicts: resolved,
        sig: String::new(),
    };
    let sig = identity
        .sign(&signing_material(&record))
        .map_err(|e| WorkspaceError::Io(e.to_string()))?;
    record.sig = sig;
    Ok(record)
}

/// Verify header structure, roster identity, agent authority and Ed25519 signature without
/// checking workspace removal cutoffs. Used both for normal verification and for recognizing
/// authentic-but-voided records or portable equivocation proofs.
pub(crate) fn authenticate_header_base(
    roster: &Roster,
    header: &RecordHeader,
) -> Result<String, WorkspaceError> {
    if header.v != RECORD_FORMAT_V1 {
        return Err(WorkspaceError::UnsupportedVersion(header.v));
    }
    if header.algo != MERGE_ALGO_V1 {
        return Err(WorkspaceError::UnsupportedAlgorithm(header.algo));
    }
    if roster.dissolved {
        return Err(WorkspaceError::Dissolved);
    }
    if header.group_id != roster.group_id {
        return Err(WorkspaceError::WrongGroup {
            expected: roster.group_id.clone(),
            actual: header.group_id.clone(),
        });
    }
    let member = roster
        .member(&header.author)
        .ok_or_else(|| WorkspaceError::UnknownAuthor(header.author.clone()))?;
    if header.author_key != member.key {
        return Err(WorkspaceError::Impersonation(header.author.clone()));
    }
    validate_agent_authority(roster, &header.author, &header.agent)?;

    if header.seq == 0 {
        return Err(WorkspaceError::BrokenChain {
            author: header.author.clone(),
            seq: header.seq,
            reason: "sequence must start at 1",
        });
    }
    if header.seq == 1 && !header.prev.is_empty() {
        return Err(WorkspaceError::BrokenChain {
            author: header.author.clone(),
            seq: header.seq,
            reason: "seq 1 must have empty prev",
        });
    }
    if header.seq > 1 && !is_sha256_hex(&header.prev) {
        return Err(WorkspaceError::BrokenChain {
            author: header.author.clone(),
            seq: header.seq,
            reason: "seq > 1 must reference a valid prev record_id",
        });
    }
    if !is_sha256_hex(&header.tree_hash) {
        return Err(WorkspaceError::Malformed("tree_hash"));
    }
    check_sorted_unique_hashes(&header.parents, "parents")?;
    check_sorted_unique_hashes(&header.resolved_conflicts, "resolved_conflicts")?;

    if !verify(&member.key, &header.sig, &header_signing_material(header)) {
        return Err(WorkspaceError::BadSignature {
            author: header.author.clone(),
            seq: header.seq,
        });
    }
    let id = header_record_id(header);
    if header.parents.iter().any(|parent| parent == &id) || header.prev == id {
        return Err(WorkspaceError::Malformed("record references itself"));
    }
    Ok(id)
}

/// Verify a standalone header against `roster` and optional owner-signed workspace cutoffs.
pub fn verify_header_standalone(
    roster: &Roster,
    cutoffs: Option<&WorkspaceCutoffs>,
    header: &RecordHeader,
) -> Result<String, WorkspaceError> {
    let id = authenticate_header_base(roster, header)?;
    if let Some(final_seq) = cutoffs.and_then(|c| c.cutoff_for(&header.author))
        && header.seq > final_seq
    {
        return Err(WorkspaceError::RemovedAuthor {
            author: header.author.clone(),
            seq: header.seq,
            final_seq,
        });
    }
    Ok(id)
}

/// Verify a full save record's structure, tree hash and signature without cutoff rejection.
pub(crate) fn authenticate_record_base(
    roster: &Roster,
    record: &SaveRecord,
) -> Result<String, WorkspaceError> {
    let header = header_of(record);
    let id = authenticate_header_base(roster, &header)?;
    validate_tree(&record.tree)?;
    let computed_tree = tree_hash(&record.tree);
    if computed_tree != record.tree_hash {
        return Err(WorkspaceError::TreeHashMismatch {
            declared: record.tree_hash.clone(),
            computed: computed_tree,
        });
    }
    Ok(id)
}

/// Verify everything about a record that depends on itself, the roster, and optional
/// owner-signed workspace cutoffs (independent from chat `removed.final_seq`).
pub fn verify_record_standalone(
    roster: &Roster,
    cutoffs: Option<&WorkspaceCutoffs>,
    record: &SaveRecord,
) -> Result<String, WorkspaceError> {
    let id = authenticate_record_base(roster, record)?;
    if let Some(final_seq) = cutoffs.and_then(|c| c.cutoff_for(&record.author))
        && record.seq > final_seq
    {
        return Err(WorkspaceError::RemovedAuthor {
            author: record.author.clone(),
            seq: record.seq,
            final_seq,
        });
    }
    Ok(id)
}

/// Verify a portable equivocation proof against `roster`.
pub fn verify_equivocation_proof(
    roster: &Roster,
    proof: &EquivocationProof,
) -> Result<[String; 2], WorkspaceError> {
    let [h0, h1] = &proof.headers;
    if h0.author != proof.author
        || h1.author != proof.author
        || h0.seq != proof.seq
        || h1.seq != proof.seq
    {
        return Err(WorkspaceError::InvalidProof(
            "headers do not match proof author/seq",
        ));
    }
    let id0 = authenticate_header_base(roster, h0)?;
    let id1 = authenticate_header_base(roster, h1)?;
    if id0 == id1 {
        return Err(WorkspaceError::InvalidProof(
            "equivocation proof headers are identical",
        ));
    }
    if id0 > id1 {
        return Err(WorkspaceError::InvalidProof(
            "equivocation proof headers must be ordered by record_id",
        ));
    }
    Ok([id0, id1])
}

fn validate_agent_authority(
    roster: &Roster,
    author: &str,
    agent: &str,
) -> Result<(), WorkspaceError> {
    if agent == "user" {
        return Ok(());
    }
    let ok = agent == agent.trim()
        && crate::actors::validate_actor_id(agent).is_ok()
        && agent_owner(agent, roster) == author;
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::UnauthorizedAgent {
            author: author.to_owned(),
            agent: agent.to_owned(),
        })
    }
}

fn check_sorted_unique_hashes(items: &[String], field: &'static str) -> Result<(), WorkspaceError> {
    let mut prev: Option<&str> = None;
    for item in items {
        if !is_sha256_hex(item) {
            return Err(WorkspaceError::Malformed(field));
        }
        if let Some(last) = prev
            && item.as_str() <= last
        {
            return Err(WorkspaceError::Malformed(field));
        }
        prev = Some(item.as_str());
    }
    Ok(())
}
