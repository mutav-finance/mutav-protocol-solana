//! The document layer (ADR 0036 decision 15): the reference implementation
//! of leaf format v1 (15b) and of the `mutav.contract-signature.v1`
//! attestation data (15e). The program never reads these (15a); they live
//! here and in `clients/js/src/refs.ts`, checked against each other through
//! `tests/fixtures/client/vectors.json`.
//!
//! ```text
//! leaf  = sha256("mutav:ref:v1" ‖ doc_type ‖ revision_le ‖ salt ‖ sha256(doc))
//! node  = sha256("mutav:ref-node:v1" ‖ min(a, b) ‖ max(a, b))
//! level = pairs left to right; an odd last node is carried up unchanged
//! order = leaves sorted by (doc_type, revision)
//! ```

use anchor_lang::{prelude::Pubkey, AnchorSerialize};
use solana_sha256_hasher::hashv;

pub const REF_LEAF_TAG: &[u8] = b"mutav:ref:v1";
pub const REF_NODE_TAG: &[u8] = b"mutav:ref-node:v1";
pub const ENVELOPE_TAG: &[u8] = b"mutav:envelope:v1";

pub fn sha256(data: &[u8]) -> [u8; 32] {
    hashv(&[data]).to_bytes()
}

/// One document in force: its leaf key and the leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefEntry {
    pub doc_type: u8,
    pub revision: u16,
    pub leaf: [u8; 32],
}

pub fn ref_leaf(doc_type: u8, revision: u16, salt: &[u8; 32], doc_hash: &[u8; 32]) -> [u8; 32] {
    hashv(&[
        REF_LEAF_TAG,
        &[doc_type],
        &revision.to_le_bytes(),
        salt,
        doc_hash,
    ])
    .to_bytes()
}

pub fn ref_node(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    hashv(&[REF_NODE_TAG, lo, hi]).to_bytes()
}

/// The leaves in tree order. Panics on an empty set or a repeated
/// `(doc_type, revision)`.
fn sorted(entries: &[RefEntry]) -> Vec<RefEntry> {
    assert!(!entries.is_empty(), "no documents");
    let mut v = entries.to_vec();
    v.sort_by_key(|e| (e.doc_type, e.revision));
    for w in v.windows(2) {
        assert!(
            (w[0].doc_type, w[0].revision) != (w[1].doc_type, w[1].revision),
            "repeated (doc_type, revision)"
        );
    }
    v
}

fn next_level(level: &[[u8; 32]]) -> Vec<[u8; 32]> {
    level
        .chunks(2)
        .map(|c| {
            if c.len() == 2 {
                ref_node(&c[0], &c[1])
            } else {
                c[0]
            }
        })
        .collect()
}

pub fn refs_root(entries: &[RefEntry]) -> [u8; 32] {
    let mut level: Vec<_> = sorted(entries).iter().map(|e| e.leaf).collect();
    while level.len() > 1 {
        level = next_level(&level);
    }
    level[0]
}

/// The proof of `(doc_type, revision)`: the sibling at each level where it
/// has one (none where it is carried up).
pub fn ref_proof(entries: &[RefEntry], doc_type: u8, revision: u16) -> Vec<[u8; 32]> {
    let sorted = sorted(entries);
    let mut i = sorted
        .iter()
        .position(|e| (e.doc_type, e.revision) == (doc_type, revision))
        .expect("document not in the set");
    let mut level: Vec<_> = sorted.iter().map(|e| e.leaf).collect();
    let mut proof = Vec::new();
    while level.len() > 1 {
        let sib = i ^ 1;
        if sib < level.len() {
            proof.push(level[sib]);
        }
        level = next_level(&level);
        i /= 2;
    }
    proof
}

pub fn verify_ref_proof(root: &[u8; 32], leaf: &[u8; 32], proof: &[[u8; 32]]) -> bool {
    proof.iter().fold(*leaf, |acc, p| ref_node(&acc, p)) == *root
}

/// `sha256("mutav:envelope:v1" ‖ salt ‖ evidence_hash)` (15e).
pub fn envelope_commitment(salt: &[u8; 32], evidence_hash: &[u8; 32]) -> [u8; 32] {
    hashv(&[ENVELOPE_TAG, salt, evidence_hash]).to_bytes()
}

/// `mutav.contract-signature.v1` data (15e), fields in the table's order,
/// little-endian, fixed-size arrays with no length prefix: 129 bytes.
#[derive(AnchorSerialize, Clone, Copy, Debug)]
pub struct ContractSignatureV1 {
    pub ref_leaf: [u8; 32],
    pub reserve: Pubkey,
    pub agency_key: [u8; 16],
    pub agency_seq: u32,
    pub doc_type: u8,
    pub revision: u16,
    pub signer_roles: u8,
    pub signed_at: i64,
    pub method: u8,
    pub envelope_commitment: [u8; 32],
}

pub const CONTRACT_SIGNATURE_V1_LEN: usize = 129;

impl ContractSignatureV1 {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CONTRACT_SIGNATURE_V1_LEN);
        self.serialize(&mut out).expect("encode");
        assert_eq!(out.len(), CONTRACT_SIGNATURE_V1_LEN);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(doc_type: u8, revision: u16) -> RefEntry {
        let salt = [doc_type ^ 0x5a; 32];
        let doc = sha256(&[doc_type, revision as u8]);
        RefEntry {
            doc_type,
            revision,
            leaf: ref_leaf(doc_type, revision, &salt, &doc),
        }
    }

    #[test]
    fn every_document_opens_for_every_size_and_order() {
        for n in 1..=9u8 {
            let mut set: Vec<_> = (1..=n).map(|t| entry(t, u16::from(t) * 3)).collect();
            let root = refs_root(&set);
            set.reverse();
            assert_eq!(refs_root(&set), root, "order-independent");
            for e in &set {
                let proof = ref_proof(&set, e.doc_type, e.revision);
                assert!(verify_ref_proof(&root, &e.leaf, &proof));
                let mut other = e.leaf;
                other[0] ^= 1;
                assert!(!verify_ref_proof(&root, &other, &proof));
            }
        }
        // One document: the root is its leaf.
        let e = entry(1, 0);
        assert_eq!(refs_root(&[e]), e.leaf);
        assert!(ref_proof(&[e], 1, 0).is_empty());
    }

    #[test]
    #[should_panic(expected = "repeated")]
    fn a_repeated_key_is_refused() {
        refs_root(&[entry(1, 1), entry(1, 1)]);
    }
}
