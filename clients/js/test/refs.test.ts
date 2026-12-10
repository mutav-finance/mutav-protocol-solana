import { describe, expect, test } from 'bun:test';
import { address } from '@solana/kit';
import {
  CONTRACT_SIGNATURE_V1_LEN,
  decodeContractSignatureV1,
  docHash,
  encodeContractSignatureV1,
  envelopeCommitment,
  openDocument,
  refLeaf,
  refProof,
  refsRoot,
  verifyRefProof,
  type RefEntry,
} from '../src';
import { hex, unhex, vectors } from './vectors';

const { documents } = vectors;

describe('leaf format v1 matches the Rust reference (ADR 0036 decision 15b)', () => {
  test('leaves, roots and proofs', async () => {
    expect(documents.refTrees.length).toBeGreaterThan(0);
    for (const t of documents.refTrees) {
      const entries: RefEntry[] = [];
      for (const d of t.docs) {
        const leaf = await refLeaf(d.docType, d.revision, unhex(d.salt), unhex(d.docHash));
        expect(hex(leaf)).toBe(d.leaf);
        entries.push({ docType: d.docType, revision: d.revision, leaf });
      }
      const root = await refsRoot(entries);
      expect(hex(root)).toBe(t.root);
      expect(hex(await refsRoot([...entries].reverse()))).toBe(t.root);
      for (const d of t.docs) {
        const proof = await refProof(entries, d.docType, d.revision);
        expect(proof.map(hex)).toEqual(d.proof);
        expect(await verifyRefProof(root, unhex(d.leaf), proof)).toBe(true);
        const other = unhex(d.leaf);
        other[0] ^= 1;
        expect(await verifyRefProof(root, other, proof)).toBe(false);
      }
    }
  });

  test('a repeated (docType, revision) and an empty set are refused', async () => {
    const leaf = new Uint8Array(32);
    expect(refsRoot([])).rejects.toThrow(/no documents/);
    expect(refsRoot([{ docType: 1, revision: 0, leaf }, { docType: 1, revision: 0, leaf }])).rejects.toThrow(/repeated/);
    expect(refLeaf(256, 0, leaf, leaf)).rejects.toThrow(RangeError);
    expect(refLeaf(1, 0x1_0000, leaf, leaf)).rejects.toThrow(RangeError);
  });

  test('the verifier opens a document against refs_root', async () => {
    const enc = new TextEncoder();
    const docs = [
      { docType: 1, revision: 0, salt: new Uint8Array(32).fill(1), document: enc.encode('lease') },
      { docType: 2, revision: 0, salt: new Uint8Array(32).fill(2), document: enc.encode('signed instrument') },
      { docType: 4, revision: 1, salt: new Uint8Array(32).fill(4), document: enc.encode('mandate rev 1') },
    ];
    const entries = await Promise.all(
      docs.map(async (d) => ({ ...d, leaf: await refLeaf(d.docType, d.revision, d.salt, await docHash(d.document)) })),
    );
    const root = await refsRoot(entries);
    for (const d of docs) {
      const proof = await refProof(entries, d.docType, d.revision);
      expect(await openDocument(root, d, proof)).toBe(true);
      // Another document, another salt or another revision does not open.
      expect(await openDocument(root, { ...d, document: enc.encode('forged') }, proof)).toBe(false);
      expect(await openDocument(root, { ...d, salt: new Uint8Array(32) }, proof)).toBe(false);
      expect(await openDocument(root, { ...d, revision: d.revision + 1 }, proof)).toBe(false);
    }
  });
});

describe('mutav.contract-signature.v1 (ADR 0036 decision 15e)', () => {
  test('encoding and envelope commitment match the Rust reference', async () => {
    for (const v of documents.contractSignature) {
      const d = v.data;
      const commitment = await envelopeCommitment(unhex(v.envelopeSalt), unhex(v.evidenceHash));
      expect(hex(commitment)).toBe(d.envelopeCommitment);
      const a = {
        refLeaf: unhex(d.refLeaf),
        reserve: address(d.reserve),
        agencyKey: unhex(d.agencyKey),
        agencySeq: d.agencySeq,
        docType: d.docType,
        revision: d.revision,
        signerRoles: d.signerRoles,
        signedAt: BigInt(d.signedAt),
        method: d.method,
        envelopeCommitment: commitment,
      };
      const bytes = encodeContractSignatureV1(a);
      expect(bytes.length).toBe(CONTRACT_SIGNATURE_V1_LEN);
      expect(hex(bytes)).toBe(v.encoded);
      const back = decodeContractSignatureV1(bytes);
      expect({ ...back, refLeaf: hex(back.refLeaf), agencyKey: hex(back.agencyKey), envelopeCommitment: hex(back.envelopeCommitment) }).toEqual({
        ...a,
        refLeaf: d.refLeaf,
        agencyKey: d.agencyKey,
        envelopeCommitment: d.envelopeCommitment,
      });
    }
  });

  test('wrong lengths are refused', () => {
    expect(() => decodeContractSignatureV1(new Uint8Array(128))).toThrow(RangeError);
  });
});
