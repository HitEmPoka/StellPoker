import {
  Address,
  TransactionBuilder,
  scValToNative,
  type Transaction,
} from "@stellar/stellar-sdk";

/** One decoded contract invocation from a transaction, shown before wallet signing. */
export interface DecodedInvocation {
  contractId: string | null;
  functionName: string | null;
  args: string[];
}

/** Contract IDs the app may sign calls to without asking again. Comma-separated env list. */
export function trustedContractIds(): Set<string> {
  const raw = process.env.NEXT_PUBLIC_TRUSTED_CONTRACT_IDS ?? "";
  return new Set(
    raw
      .split(",")
      .map((id) => id.trim())
      .filter(Boolean)
  );
}

function displayValue(value: unknown): string {
  if (typeof value === "bigint") return value.toString();
  if (value instanceof Uint8Array) return Buffer.from(value).toString("hex");
  if (typeof value === "object" && value !== null) return JSON.stringify(value, (_k, v) =>
    typeof v === "bigint" ? v.toString() : v
  );
  return String(value);
}

/**
 * Decodes every Soroban invocation in a transaction envelope so a player can
 * see what they are signing. Non-invocation operations are reported with null fields.
 */
export function decodeInvocations(txXdr: string, networkPassphrase: string): DecodedInvocation[] {
  const tx = TransactionBuilder.fromXDR(txXdr, networkPassphrase) as Transaction;
  const decoded: DecodedInvocation[] = [];
  for (const op of tx.operations) {
    if (op.type !== "invokeHostFunction") {
      decoded.push({ contractId: null, functionName: null, args: [] });
      continue;
    }
    const func = (op as unknown as { func: { switch(): { name: string }; invokeContract(): {
      contractAddress(): unknown; functionName(): Buffer; args(): unknown[]; } } }).func;
    if (func.switch().name !== "hostFunctionTypeHostFunctionTypeInvokeContract") {
      decoded.push({ contractId: null, functionName: null, args: [] });
      continue;
    }
    const invoke = func.invokeContract();
    decoded.push({
      contractId: Address.fromScAddress(invoke.contractAddress() as never).toString(),
      functionName: invoke.functionName().toString(),
      args: invoke.args().map((arg) => displayValue(scValToNative(arg as never))),
    });
  }
  return decoded;
}

/** Thrown when a transaction calls a contract the app does not trust, without explicit confirmation. */
export class UnrecognisedContractError extends Error {
  constructor(public readonly contractIds: string[]) {
    super(`Transaction calls an unrecognised contract: ${contractIds.join(", ")}`);
    this.name = "UnrecognisedContractError";
  }
}

/**
 * Warns about and blocks invocations of untrusted contracts. Trusted contracts
 * pass; any other contract needs `confirmed` set by an explicit player decision.
 */
export function assertTrustedInvocations(
  invocations: DecodedInvocation[],
  trusted: Set<string>,
  confirmed: boolean
): void {
  const unknown = invocations
    .map((inv) => inv.contractId)
    .filter((id): id is string => id !== null && !trusted.has(id));
  if (unknown.length > 0 && !confirmed) {
    console.warn("Unrecognised contract in transaction", unknown);
    throw new UnrecognisedContractError([...new Set(unknown)]);
  }
}
