import { getNetworkDetails } from "@stellar/freighter-api";
import type { WalletType } from "./wallet";

/** The wallet is set to a different Stellar network from the one the app expects. */
export class NetworkMismatchError extends Error {
  constructor(
    public readonly expectedPassphrase: string,
    public readonly actualPassphrase: string | null
  ) {
    super("Your wallet is on a different Stellar network than this app. Switch the wallet network and try again.");
    this.name = "NetworkMismatchError";
  }
}

/**
 * Checks the wallet's active network against the expected passphrase. Runs before
 * every signature request, so a mismatch is caught before any transaction is sent.
 * Lobstr exposes no network query here, so only Freighter is checked.
 */
export async function assertWalletNetwork(
  walletType: WalletType,
  expectedPassphrase: string
): Promise<void> {
  if (walletType !== "freighter") return;
  const details = await getNetworkDetails();
  if (details.error) {
    throw new Error("Could not read the wallet network");
  }
  if (details.networkPassphrase !== expectedPassphrase) {
    throw new NetworkMismatchError(expectedPassphrase, details.networkPassphrase ?? null);
  }
}
