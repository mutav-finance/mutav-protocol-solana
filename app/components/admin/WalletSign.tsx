"use client";

/**
 * The one /admin path that asks a wallet to sign (Julia 2026-12-10). /admin
 * holds no admin authority: admin-multisig kinds (`SIGNER_GROUP` "admin") are
 * exported for the Squads app, and only a localnet build (the admin a plain
 * local key; the Squads app cannot reach a local validator) signs them here.
 * Everything else is signed by the connected wallet on every cluster: role-key
 * kinds (the pauser's pause, a guardian's veto, the proposed key's accept),
 * enabled only for a wallet holding that key, and permissionless kinds, for
 * any wallet. /api/tx/build refuses admin-multisig kinds off localnet, and the
 * program checks every signer.
 */
import type { ReactNode } from "react";
import { Mono } from "@/components/Mono";
import { useWallet } from "@/components/WalletProvider";
import { Action, Note, useLive } from "@/components/demo/shared";
import { walletSigners } from "@/lib/admin";
import { SIGNER_GROUP, expectedSigner, type TxKind, type TxRequest } from "@/lib/tx-kinds";

/**
 * Exactly "localnet", as a literal `process.env.NEXT_PUBLIC_CLUSTER` read so
 * `next build` inlines it and drops the admin signing branch from devnet
 * bundles (fails closed on any other spelling `parseCluster` would still accept).
 */
export const LOCAL_SIGNING = process.env.NEXT_PUBLIC_CLUSTER === "localnet";

/** Does /admin offer a wallet button for `ix` on this build? */
export const walletSigns = (ix: TxKind) => SIGNER_GROUP[ix] !== "admin" || LOCAL_SIGNING;

export function WalletSign({
  label,
  ix,
  request,
  variant,
  disabled,
  outside,
  children,
}: {
  label: string;
  ix: TxKind;
  request: TxRequest | null | (() => Promise<TxRequest | null>);
  variant?: "default" | "outline" | "destructive-outline";
  disabled?: boolean;
  /** For an admin-multisig kind off localnet: how it is sent instead. */
  outside?: ReactNode;
  /** Inputs for the request: shown only with the button. */
  children?: ReactNode;
}) {
  if (!walletSigns(ix)) {
    return (
      <Note>
        <Mono>{ix}</Mono> is signed by the {expectedSigner(ix)} outside this app: /admin has no admin authority. {outside}
      </Note>
    );
  }
  return (
    <>
      {children}
      {SIGNER_GROUP[ix] === "role" && typeof request !== "function" && request ? <KeyGate ix={ix} request={request} label={label} variant={variant} disabled={disabled} /> : <Action label={label} ix={ix} request={request} variant={variant} disabled={disabled} />}
    </>
  );
}

/** A role-key action: enabled only for a connected wallet holding a key the program accepts. */
function KeyGate({ ix, request, label, variant, disabled }: { ix: TxKind; request: TxRequest; label: string; variant?: "default" | "outline" | "destructive-outline"; disabled?: boolean }) {
  const { address } = useWallet();
  const { reserve } = useLive();
  const keys = walletSigners(request, reserve) ?? [];
  const holds = !!address && keys.includes(address);
  return (
    <>
      <Action label={label} ix={ix} request={request} variant={variant} disabled={disabled || !holds} />
      {!holds && <Note tone="dim">Signed by the {expectedSigner(ix)} from its own wallet: {address ? "the connected wallet holds none of those keys" : "connect that wallet"}.</Note>}
    </>
  );
}
