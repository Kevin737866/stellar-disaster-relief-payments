import {
  SorobanRpc,
  TransactionBuilder,
  Networks,
  Keypair,
  Contract,
  Address,
  nativeToScVal,
  scValToNative
} from 'stellar-sdk';
const { Server } = SorobanRpc;
type Server = SorobanRpc.Server;

import { OfflineSigner, OfflineEnvelope } from './offlineSigner';
import {
  EmergencyFund,
  DisbursementRecord,
  DeploymentOptions,
  NetworkConfig,
  BATCH_MAX_SIZE,
} from './types';
import { ReadCache } from './readCache';
import { validateAddress, validateAddressList } from './validation';
import { withRetry } from './retry';

/**
 * Maximum number of entries accepted by the on-chain batch disbursement
 * contract. Keep this in sync with `MAX_BATCH_SIZE` in `src/aid_registry.rs`.
 */
export const MAX_BATCH_SIZE = BATCH_MAX_SIZE;

/** A batch must contain at least one entry. */
export const MIN_BATCH_SIZE = 1;

export class AidClient {
  private server: any;
  private contract: any;
  private config: NetworkConfig;
  readonly cache: ReadCache;

  constructor(config: NetworkConfig) {
    this.config = config;
    this.server = new Server(config.rpcUrl);
    this.contract = new Contract(config.contractIds.aidRegistry);
    this.cache = new ReadCache(config);
  }

  /**
   * Base fee (stroops) used for transactions. Configurable via `config.baseFee`
   * to handle congestion; defaults to '100'.
   */
  private getBaseFee(): string {
    const fee = (this.config as any).baseFee;
    if (fee === undefined || fee === null || fee === '') return '100';
    if (typeof fee !== 'string' || !/^\d+$/.test(fee) || Number(fee) <= 0) {
      throw new Error('Invalid baseFee: expected a positive integer string in stroops');
    }
    return fee;
  }

  /**
   * Deploy emergency fund for disaster response
   */
  async deployEmergencyFund(
    adminKey: string,
    fundId: string,
    name: string,
    description: string,
    totalAmount: string,
    disasterType: string,
    geographicScope: string,
    expiresAt: number,
    releaseTriggers: string[],
    requiredSignatures: number
  ): Promise<string> {
    validateAddressList(releaseTriggers, 'releaseTriggers');
    const adminKeypair = Keypair.fromSecret(adminKey);
    const adminAccount = await withRetry<any>(() => this.server.getAccount(adminKeypair.publicKey()));

    const tx = new TransactionBuilder(adminAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(
        this.contract.call(
          "create_fund",
          ...[
            new Address(adminKeypair.publicKey()).toScVal(),
            nativeToScVal(fundId),
            nativeToScVal(name),
            nativeToScVal(description),
            nativeToScVal(totalAmount),
            nativeToScVal(disasterType),
            nativeToScVal(geographicScope),
            nativeToScVal(expiresAt),
            nativeToScVal(releaseTriggers),
            nativeToScVal(requiredSignatures)
          ]
        )
      )
      .setTimeout(30)
      .build();

    tx.sign(adminKeypair);
    const result = await withRetry<any>(() => this.server.sendTransaction(tx));

    if (result.status === 'SUCCESS') {
      this.cache.invalidate('aid:listActiveFunds');
      return fundId;
    } else {
      throw new Error(`Failed to deploy emergency fund: ${result.status}`);
    }
  }

  /**
   * Trigger disbursement with multi-sig approval
   */
  async triggerDisbursement(
    requesterKey: string,
    fundId: string,
    beneficiary: string,
    amount: string,
    purpose: string,
    approvers: string[]
  ): Promise<string> {
    validateAddress(beneficiary, 'beneficiary');
    validateAddressList(approvers, 'approvers');
    const requesterKeypair = Keypair.fromSecret(requesterKey);
    const requesterAccount = await withRetry<any>(() => this.server.getAccount(requesterKeypair.publicKey()));

    const tx = new TransactionBuilder(requesterAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(
        this.contract.call(
          "submit_disbursement",
          ...[
            new Address(requesterKeypair.publicKey()).toScVal(),
            nativeToScVal(fundId),
            nativeToScVal(beneficiary),
            nativeToScVal(amount),
            nativeToScVal(purpose),
            nativeToScVal(approvers)
          ]
        )
      )
      .setTimeout(30)
      .build();

    tx.sign(requesterKeypair);
    const result = await withRetry<any>(() => this.server.sendTransaction(tx));

    if (result.status === 'SUCCESS') {
      this.cache.invalidate(`aid:fund:${fundId}`);
      this.cache.invalidate(`aid:disbursements:${fundId}`);
      return `Disbursement submitted for fund ${fundId}`;
    } else {
      throw new Error(`Failed to submit disbursement: ${result.status}`);
    }
  }

  /**
   * Submit multiple disbursements atomically in a single transaction.
   * All entries succeed or all fail — no partial state.
   *
   * Batches are limited to `MAX_BATCH_SIZE` (100) entries, matching the
   * on-chain limit. Split larger requests into multiple atomic batches.
   *
   * @param requesterKey  Secret key of the requester
   * @param fundId        Fund to draw from
   * @param entries       Array of { beneficiary, amount, purpose }
   * @param approvers     Secret keys of multi-sig approvers
   * @returns Array of disbursement IDs created on-chain
   */
  async triggerBatchDisbursement(
    requesterKey: string,
    fundId: string,
    entries: Array<{ beneficiary: string; amount: string; purpose: string }>,
    approvers: string[]
  ): Promise<string[]> {
    if (entries.length < MIN_BATCH_SIZE) {
      throw new Error('Batch must contain at least one entry');
    }
    if (entries.length > MAX_BATCH_SIZE) {
      throw new Error(
        `Batch contains ${entries.length} entries; the maximum is ${MAX_BATCH_SIZE}. ` +
          'Split the request into smaller batches.'
      );
    }

    const requesterKeypair = Keypair.fromSecret(requesterKey);
    const requesterAccount = await this.server.getAccount(requesterKeypair.publicKey());

    // Build the entries as a Vec of tuples for the contract call
    const entriesScVal = nativeToScVal(
      entries.map(e => [e.beneficiary, e.amount, e.purpose])
    );

    const tx = new TransactionBuilder(requesterAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(
        this.contract.call(
          'submit_batch_disbursement',
          ...[
            new Address(requesterKeypair.publicKey()).toScVal(),
            nativeToScVal(fundId),
            entriesScVal,
            nativeToScVal(approvers),
          ]
        )
      )
      .setTimeout(30)
      .build();

    tx.sign(requesterKeypair);
    const result = await this.server.sendTransaction(tx);

    if (result.status === 'SUCCESS') {
      // Prefer contract return value when available; fall back to meta XDR for
      // older client/server shapes. Validate to avoid silent misinterpretation.
      let parsed: unknown = undefined;
      const retval = (result as any)?.result?.retval ?? (result as any)?.returnValue;
      if (retval !== undefined && retval !== null) {
        parsed = scValToNative(retval);
      } else if ((result as any)?.resultMetaXdr) {
        try {
          parsed = scValToNative((result as any).resultMetaXdr);
        } catch {
          parsed = undefined;
        }
      }

      if (Array.isArray(parsed)) {
        return parsed.map((id) => String(id));
      }
      if (parsed === undefined || parsed === null) {
        throw new Error(
          'Batch disbursement succeeded but no contract return value could be parsed. ' +
          'Ensure the RPC response includes a return value (result.retval) for this contract version.'
        );
      }
      throw new Error(`Batch disbursement returned unexpected result shape: ${typeof parsed}`);
    } else {
      throw new Error(`Batch disbursement failed: ${result.status}`);
    }
  }

  /**
   * Get fund details
   */
  async getFund(fundId: string): Promise<EmergencyFund | null> {
    return this.cache.get(`aid:fund:${fundId}`, async () => {
      try {
        const result = await this.contract.call("get_fund", nativeToScVal(fundId));
        return scValToNative(result.result.retval);
      } catch (error) {
        console.error('Failed to get fund:', error);
        return null;
      }
    });
  }

  /**
   * List all active emergency funds
   */
  async listActiveFunds(): Promise<EmergencyFund[]> {
    return this.cache.get('aid:listActiveFunds', async () => {
      try {
        const result = await this.contract.call("list_active_funds");
        return scValToNative(result.result.retval);
      } catch (error) {
        console.error('Failed to list active funds:', error);
        return [];
      }
    });
  }

  /**
   * Get disbursement history for a fund
   */
  async getDisbursements(fundId: string): Promise<DisbursementRecord[]> {
    return this.cache.get(`aid:disbursements:${fundId}`, async () => {
      try {
        const result = await this.contract.call("get_disbursements", nativeToScVal(fundId));
        return scValToNative(result.result.retval);
      } catch (error) {
        console.error('Failed to get disbursements:', error);
        return [];
      }
    });
  }

  /**
   * Monitor fund pool status
   */
  private toBigIntAmount(value: unknown, field: string): bigint {
    if (typeof value === 'bigint') return value;
    if (typeof value === 'number') {
      if (!Number.isFinite(value) || !Number.isInteger(value)) {
        throw new Error(`Invalid ${field}: expected integer-compatible amount`);
      }
      return BigInt(value);
    }
    if (typeof value === 'string' && /^-?\d+$/.test(value.trim())) {
      return BigInt(value.trim());
    }
    throw new Error(`Invalid ${field}: unsupported amount type ${typeof value}`);
  }

  async monitorFundPool(fundId: string): Promise<{
    totalAmount: string;
    releasedAmount: string;
    remainingAmount: string;
    isActive: boolean;
    expiresAt: number;
  }> {
    const fund = await this.getFund(fundId);
    if (!fund) {
      throw new Error(`Fund ${fundId} not found`);
    }

    const totalAmount = this.toBigIntAmount((fund as any).totalAmount, 'totalAmount');
    const releasedAmount = this.toBigIntAmount((fund as any).releasedAmount, 'releasedAmount');
    const remainingAmount = totalAmount - releasedAmount;

    return {
      totalAmount: totalAmount.toString(),
      releasedAmount: releasedAmount.toString(),
      remainingAmount: remainingAmount.toString(),
      isActive: Boolean((fund as any).isActive),
      expiresAt: Number((fund as any).expiresAt)
    };
  }

  /**
   * Cleanup expired funds
   */
  async cleanupExpiredFunds(adminKey: string): Promise<string> {
    const adminKeypair = Keypair.fromSecret(adminKey);
    const adminAccount = await withRetry<any>(() => this.server.getAccount(adminKeypair.publicKey()));

    const tx = new TransactionBuilder(adminAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(this.contract.call("cleanup_expired_funds"))
      .setTimeout(30)
      .build();

    tx.sign(adminKeypair);
    const result = await withRetry<any>(() => this.server.sendTransaction(tx));

    if (result.status === 'SUCCESS') {
      return 'Expired funds cleaned up successfully';
    } else {
      throw new Error(`Failed to cleanup expired funds: ${result.status}`);
    }
  }

  /**
   * Create multiple funds for large-scale disaster response
   */
  async deployRapidResponse(
    adminKey: string,
    disasterId: string,
    disasterType: string,
    affectedArea: string,
    totalBudget: string,
    fundCategories: Array<{
      name: string;
      percentage: number;
      description: string;
    }>
  ): Promise<string[]> {
    const fundIds: string[] = [];
    const adminKeypair = Keypair.fromSecret(adminKey);

    for (const category of fundCategories) {
      const fundId = `${disasterId}_${category.name.toLowerCase().replace(/\s+/g, '_')}`;
      const amount = (BigInt(totalBudget) * BigInt(category.percentage) / BigInt(100)).toString();

      try {
        await this.deployEmergencyFund(
          adminKey,
          fundId,
          `${category.name} - ${disasterId}`,
          category.description,
          amount,
          disasterType,
          affectedArea,
          Date.now() + (30 * 24 * 60 * 60 * 1000), // 30 days from now
          [adminKeypair.publicKey()],
          1
        );
        fundIds.push(fundId);
      } catch (error) {
        console.error(`Failed to create fund ${fundId}:`, error);
      }
    }

    return fundIds;
  }

  /**
   * Generate a minimised QR code for fund information (offline access).
   *
   * Payload contains only the fields a scanner needs to look up and display
   * the fund.  Financial amounts and internal state are intentionally omitted
   * — the scanner should query the contract for live details after verifying
   * `fundId`.
   *
   * The QR carries its own `qrExpiresAt` expiry (default 24 h) that is
   * independent of the fund's own `expiresAt`, so a QR printed for a field
   * agent cannot be replayed indefinitely even if the fund is still active.
   *
   * @param fundId  - Opaque fund identifier.
   * @param fund    - Fund record to generate the QR for.
   * @param qrTtlMs - Optional QR-specific TTL in milliseconds (default 24 h).
   * @returns JSON string representing the minimised QR payload.
   *
   * @see docs/QR_PAYLOADS.md for full field documentation and scanner guidance.
   */
  generateFundQRCode(
    fundId: string,
    fund: EmergencyFund,
    qrTtlMs: number = 24 * 60 * 60 * 1000
  ): string {
    const qrData = {
      type: 'emergency_fund',
      v: 1,                          // payload version for future schema evolution
      fundId,
      disasterType: fund.disasterType,
      // NOTE: fund.name is included as a human-readable label only; no PII.
      // fund.totalAmount and fund.releasedAmount are intentionally omitted —
      // the scanner must query the contract for live financial state.
      name: fund.name,
      // fund.expiresAt: when the fund itself expires (do not use for QR validation)
      fundExpiresAt: fund.expiresAt,
      // qrExpiresAt: when this specific QR image expires (independent of fund)
      qrExpiresAt: Date.now() + qrTtlMs,
      timestamp: Date.now()
    };

    return JSON.stringify(qrData);
  }

  /**
   * Validate a fund QR code.
   *
   * Checks both the QR-specific expiry (`qrExpiresAt`) and confirms the fund
   * still exists on-chain.  Returns `false` for any expired or invalid QR.
   */
  async validateFundQRCode(qrCodeData: string): Promise<boolean> {
    try {
      const data = JSON.parse(qrCodeData);

      if (data.type !== 'emergency_fund') {
        return false;
      }

      // Check QR-specific expiry first (fast, no network call)
      if (data.qrExpiresAt && Date.now() > data.qrExpiresAt) {
        return false;
      }

      // Legacy: also respect fund-level expiry if qrExpiresAt is absent
      if (!data.qrExpiresAt && data.expiresAt && Date.now() > data.expiresAt) {
        return false;
      }

      // Verify fund exists on chain
      return (await this.getFund(data.fundId)) !== null;
    } catch (error) {
      return false;
    }
  }

  /**
   * Get fund statistics for reporting
   */
  async getFundStatistics(fundId: string): Promise<{
    totalDisbursements: number;
    totalAmountDisbursed: string;
    averageDisbursement: string;
    lastDisbursement: number | null;
    beneficiariesReached: number;
  }> {
    const disbursements = await this.getDisbursements(fundId);
    const beneficiaries = new Set(disbursements.map(d => d.beneficiary));

    const totalAmount = disbursements.reduce((sum, d) =>
      sum + BigInt(d.amount), BigInt(0)
    );

    const averageDisbursement = disbursements.length > 0
      ? (totalAmount / BigInt(disbursements.length)).toString()
      : '0';

    const lastDisbursement = disbursements.length > 0
      ? Math.max(...disbursements.map(d => d.timestamp))
      : null;

    return {
      totalDisbursements: disbursements.length,
      totalAmountDisbursed: totalAmount.toString(),
      averageDisbursement,
      lastDisbursement,
      beneficiariesReached: beneficiaries.size
    };
  }


  /**
   * Build an unsigned transaction for deploying an emergency fund.
   * Returns an OfflineEnvelope that can be signed offline and submitted later.
   *
   * Timeout choice: uses `setTimeout(0)` (no time bounds) intentionally for
   * offline/air-gapped signing flows where the transaction may be signed and
   * transported before submission. Trade-off: the envelope does not expire at
   * the transaction layer, so operators should control staleness via external
   * process controls (custody window, nonce/sequence management, and rejection of
   * stale envelopes at submission time).
   */
  async buildOfflineDeployFund(
    sourcePublicKey: string,
    fundId: string,
    name: string,
    description: string,
    totalAmount: string,
    disasterType: string,
    geographicScope: string,
    expiresAt: number,
    releaseTriggers: string[],
    requiredSignatures: number
  ): Promise<OfflineEnvelope> {
    const sourceAccount = await this.server.getAccount(sourcePublicKey);
    const tx = new TransactionBuilder(sourceAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(
        this.contract.call(
          'create_fund',
          ...[
            new Address(sourcePublicKey).toScVal(),
            nativeToScVal(fundId), nativeToScVal(name), nativeToScVal(description),
            nativeToScVal(totalAmount), nativeToScVal(disasterType),
            nativeToScVal(geographicScope), nativeToScVal(expiresAt),
            nativeToScVal(releaseTriggers), nativeToScVal(requiredSignatures),
          ]
        )
      )
      .setTimeout(0)
      .build();
    return OfflineSigner.serialize(tx);
  }

  /**
   * Build an unsigned transaction for triggering a disbursement.
   *
   * Timeout choice: uses `setTimeout(0)` (no time bounds) intentionally for
   * offline/air-gapped signing flows where signing/submission may be delayed.
   * Trade-off: no transaction-level expiry means callers must manage replay/
   * staleness operationally (sequence checks, controlled transport, and explicit
   * submission windows).
   */
  async buildOfflineDisbursement(
    sourcePublicKey: string,
    fundId: string,
    beneficiary: string,
    amount: string,
    purpose: string,
    approvers: string[]
  ): Promise<OfflineEnvelope> {
    const sourceAccount = await this.server.getAccount(sourcePublicKey);
    const tx = new TransactionBuilder(sourceAccount, {
      fee: this.getBaseFee(),
      networkPassphrase: this.getNetworkPassphrase(),
    })
      .addOperation(
        this.contract.call(
          'submit_disbursement',
          ...[
            new Address(sourcePublicKey).toScVal(),
            nativeToScVal(fundId), nativeToScVal(beneficiary),
            nativeToScVal(amount), nativeToScVal(purpose), nativeToScVal(approvers),
          ]
        )
      )
      .setTimeout(0)
      .build();
    return OfflineSigner.serialize(tx);
  }
  private getNetworkPassphrase(): string {
    switch (this.config.network) {
      case 'testnet':
        return Networks.TESTNET;
      case 'mainnet':
        return Networks.PUBLIC;
      case 'standalone':
        return Networks.STANDALONE;
      default:
        throw new Error('Unsupported network');
    }
  }
}
