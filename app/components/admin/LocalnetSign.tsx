"use client";

/**
 * The one /admin path that asks a wallet to sign: localnet builds only
 * (`NEXT_PUBLIC_CLUSTER`, inlined at build time), because the Squads app
 * cannot reach a local validator. Everywhere else /admin is read-only (#152;
 * founder decision 2026-12-06): this renders a note naming who signs the
 * instruction outside this app, and no button. The server refuses an admin
 * action for a wallet off localnet too (`/api/tx/build`).
 */
import type { ReactNode } from "react";
import { Mono } from "@/components/Mono";
import { Action, Note } from "@/components/demo/shared";
import { expectedSigner, type TxKind, type TxRequest } from "@/lib/tx-kinds";

/**
 * Exactly "localnet", as a literal `process.env.NEXT_PUBLIC_CLUSTER` read so
 * `next build` inlines it and drops the signing branch from devnet bundles
 * (fails closed on any other spelling `parseCluster` would still accept).
 */
export const LOCAL_SIGNING = process.env.NEXT_PUBLIC_CLUSTER === "localnet";

export function LocalnetSign({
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
  /** Off localnet: how to send it instead (a script, the Squads app). */
  outside?: ReactNode;
  /** Inputs for the request: shown on localnet only. */
  children?: ReactNode;
}) {
  if (!LOCAL_SIGNING) {
    return (
      <Note>
        <Mono>{ix}</Mono> is signed by the {expectedSigner(ix)} outside this app: /admin never asks a wallet to sign. {outside}
      </Note>
    );
  }
  return (
    <>
      {children}
      <Action label={label} ix={ix} request={request} variant={variant} disabled={disabled} />
    </>
  );
}
