import {
  Account,
  Address,
  Contract,
  Networks,
  TransactionBuilder,
  Keypair,
  BASE_FEE,
  SorobanRpc,
  scValToNative,
  nativeToScVal,
} from 'stellar-sdk';

export interface ExpiryNotification {
  id: string;
  fundId: string;
  fundName: string;
  expiresAt: number;
  daysUntilExpiry: number;
  totalAmount: string;
  releasedAmount: string;
  availableAmount: string;
  adminAddress: string;
  notificationSentAt: number;
  notificationStatus: 'pending' | 'sent' | 'acknowledged';
}

export interface ExpiryNotificationConfig {
  notificationThresholdDays: number; // Days before expiry to send notification
  enableAutoNotifications: boolean;
  emailTemplate?: string;
  smsTemplate?: string;
}

export type FundExpiryNotificationIdSource = 'contract' | 'correlation';

export interface RegisterFundExpiryNotificationResult {
  success: boolean;
  transactionHash: string;
  /**
   * Identifier for the registered notification.
   * - `contract`: decoded from a confirmed contract transaction result.
   * - `correlation`: client-generated correlation ID derived from the transaction
   *   hash returned by the submission when the contract does not expose an ID.
   *   This is traceable to the submitted transaction, not a contract-returned ID.
   */
  notificationId: string;
  /** How `notificationId` was derived. */
  notificationIdSource: FundExpiryNotificationIdSource;
}

export interface NotificationLog {
  id: string;
  fundId: string;
  notificationType: 'email' | 'sms' | 'in-app' | 'webhook';
  recipient: string;
  sentAt: number;
  status: 'sent' | 'failed' | 'bounced' | 'acknowledged';
  message: string;
  retryCount: number;
}

// ---------------------------------------------------------------------------
// Notification store
// ---------------------------------------------------------------------------

/**
 * Pluggable persistence layer for notification log records.
 *
 * The default implementation (`InMemoryNotificationStore`) is suitable for
 * testing and single-process deployments. Production callers should provide
 * a database-backed implementation and pass it to the constructor.
 *
 * Both methods must be scoped to `fundId`:
 * - `append` persists one record; throws on write failure.
 * - `getByFund` returns all records for the given fund in ascending `sentAt`
 *   order; throws on read failure; returns `[]` only when the fund truly has
 *   no history.
 */
export interface NotificationStore {
  append(log: NotificationLog): Promise<void>;
  getByFund(fundId: string): Promise<NotificationLog[]>;
}

/**
 * In-memory notification store ordered by insertion time.
 * Records are stored in a `Map<fundId, NotificationLog[]>`.
 */
export class InMemoryNotificationStore implements NotificationStore {
  private readonly store = new Map<string, NotificationLog[]>();

  async append(log: NotificationLog): Promise<void> {
    const existing = this.store.get(log.fundId) ?? [];
    existing.push(log);
    this.store.set(log.fundId, existing);
  }

  /**
   * Returns records for `fundId` sorted ascending by `sentAt`.
   * Returns an empty array — not an error — when no records exist.
   */
  async getByFund(fundId: string): Promise<NotificationLog[]> {
    const records = this.store.get(fundId) ?? [];
    return records.slice().sort((a, b) => a.sentAt - b.sentAt);
  }
}

// ---------------------------------------------------------------------------
// Fund expiry data
// ---------------------------------------------------------------------------

/**
 * Expiry and balance data for one fund, as `checkExpiringFunds` needs it.
 * Amounts are integer strings in the fund's smallest unit.
 */
export interface FundExpiryRecord {
  fundId: string;
  fundName: string;
  /** Unix seconds. `0` (or any non-positive / non-finite value) means the fund never expires. */
  expiresAt: number;
  totalAmount: string;
  releasedAmount: string;
  /** `false` for deactivated funds. Defaults to `true` when omitted. */
  isActive?: boolean;
  /** Contract lifecycle status (`active`, `triggered`, `released`, `recalled`, `expired`, `archived`). */
  status?: string;
  /** Who to notify. Defaults to the client's signing key when omitted. */
  adminAddress?: string;
}

/**
 * Source of fund expiry data for `checkExpiringFunds`.
 *
 * `getFund` resolves to `null` when the fund does not exist, and rejects on
 * any transport or decoding failure. It must never turn an error into `null`.
 */
export interface FundExpiryDataProvider {
  getFund(fundId: string): Promise<FundExpiryRecord | null>;
}

/** Lifecycle statuses whose remaining balance can still be acted on. */
const NOTIFIABLE_FUND_STATUSES = new Set(['active', 'triggered']);

const SECONDS_PER_DAY = 24 * 60 * 60;

function toAmountString(value: unknown, field: string, fundId: string): string {
  if (typeof value === 'bigint') return value.toString();
  if (typeof value === 'number' && Number.isSafeInteger(value)) return String(value);
  if (typeof value === 'string' && /^\d+$/.test(value.trim())) return value.trim();
  throw new Error(`fund ${fundId}: ${field} is not an integer amount`);
}

function toSeconds(value: unknown, fundId: string): number {
  if (typeof value === 'bigint') return Number(value);
  if (typeof value === 'number') return value;
  if (typeof value === 'string' && /^\d+$/.test(value.trim())) return Number(value.trim());
  throw new Error(`fund ${fundId}: expires_at is not a timestamp`);
}

/**
 * Reads fund expiry data from the aid registry contract's `get_fund` view by
 * simulating the call (no transaction is submitted).
 */
export class ContractFundExpiryDataProvider implements FundExpiryDataProvider {
  constructor(
    private readonly contractId: string,
    private readonly server: any,
    private readonly networkPassphrase: string,
    private readonly sourcePublicKey: string
  ) {}

  async getFund(fundId: string): Promise<FundExpiryRecord | null> {
    if (typeof this.server?.simulateTransaction !== 'function') {
      throw new Error('server does not support simulateTransaction; pass a FundExpiryDataProvider');
    }
    const contract = new Contract(this.contractId) as any;
    const transaction = new TransactionBuilder(new Account(this.sourcePublicKey, '0'), {
      fee: BASE_FEE,
      networkPassphrase: this.networkPassphrase,
    })
      .addOperation(contract.call('get_fund', nativeToScVal(fundId)))
      .setTimeout(300)
      .build();

    const response = await this.server.simulateTransaction(transaction);
    const error = response?.error ?? response?.result?.error;
    if (error !== undefined && error !== null) {
      throw new Error(`get_fund(${fundId}) simulation failed: ${String(error)}`);
    }
    // `null` is a decoded `Option::None`; only an absent field means "no value".
    const result = response?.result;
    const retval =
      result && typeof result === 'object' && 'retval' in result ? result.retval : response?.returnValue;
    if (retval === undefined) {
      throw new Error(`get_fund(${fundId}) simulation returned no value`);
    }
    const fund = retval !== null && typeof retval === 'object' && typeof (retval as any)._switch === 'function'
      ? scValToNative(retval as any)
      : retval;
    // `Option::None` decodes to null/undefined: the fund does not exist.
    if (fund === null || fund === undefined) return null;
    return ContractFundExpiryDataProvider.toRecord(fundId, fund as Record<string, unknown>);
  }

  /** Maps the contract's `EmergencyFund` (snake_case) to a `FundExpiryRecord`. */
  static toRecord(fundId: string, fund: Record<string, unknown>): FundExpiryRecord {
    if (typeof fund !== 'object') {
      throw new Error(`fund ${fundId}: unexpected get_fund result`);
    }
    return {
      fundId,
      fundName: typeof fund.name === 'string' ? fund.name : fundId,
      expiresAt: toSeconds(fund.expires_at, fundId),
      totalAmount: toAmountString(fund.total_amount, 'total_amount', fundId),
      releasedAmount: toAmountString(fund.released_amount, 'released_amount', fundId),
      isActive: typeof fund.is_active === 'boolean' ? fund.is_active : undefined,
      status: typeof fund.current_status === 'string' ? fund.current_status : undefined,
    };
  }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/**
 * Fund Expiry Notifications Client
 * Manages notifications to admins when funds are about to expire.
 *
 * @param contractId         Soroban contract address.
 * @param signingKey         Keypair used to sign transactions.
 * @param server             Horizon server instance.
 * @param notificationConfig Threshold and channel configuration.
 * @param networkPassphrase  Stellar network passphrase.
 * @param notificationStore  Persistence layer for notification logs.
 *                           Defaults to `InMemoryNotificationStore`.
 * @param fundDataProvider   Source of fund expiry/balance data for
 *                           `checkExpiringFunds`. Defaults to reading the
 *                           contract's `get_fund` view via `server.simulateTransaction`.
 */
export class FundExpiryNotificationsClient {
  private contractId: string;
  private signingKey: Keypair;
  private server: any;
  private networkPassphrase: string;
  private notificationConfig: ExpiryNotificationConfig;
  private readonly store: NotificationStore;
  private readonly fundData: FundExpiryDataProvider;

  constructor(
    contractId: string,
    signingKey: Keypair,
    server: any,
    notificationConfig: ExpiryNotificationConfig = {
      notificationThresholdDays: 7, // Notify 7 days before expiry
      enableAutoNotifications: true,
    },
    networkPassphrase: string = Networks.TESTNET,
    notificationStore: NotificationStore = new InMemoryNotificationStore(),
    fundDataProvider?: FundExpiryDataProvider
  ) {
    this.contractId = contractId;
    this.signingKey = signingKey;
    this.server = server;
    this.networkPassphrase = networkPassphrase;
    this.notificationConfig = notificationConfig;
    this.store = notificationStore;
    this.fundData =
      fundDataProvider ??
      new ContractFundExpiryDataProvider(contractId, server, networkPassphrase, signingKey.publicKey());
  }

  /**
   * Registers a notification threshold for a fund.
   * Triggers notifications when fund expiry approaches.
   *
   * The returned `notificationId` is traceable to a confirmed contract result
   * when the contract exposes an ID. If the contract does not expose a
   * notification ID, a clearly named transaction-hash correlation ID is
   * returned instead (`notificationIdSource: 'correlation'`).
   */
  async registerFundExpiryNotification(
    adminAddress: string,
    fundId: string,
    fundName: string,
    expiresAt: number,
    notificationEmail: string
  ): Promise<RegisterFundExpiryNotificationResult> {
    try {
      const sourceAccount = await this.server.loadAccount(adminAddress);
      const contract = new Contract(this.contractId) as any;

      const transaction = new TransactionBuilder(sourceAccount, {
        fee: BASE_FEE,
        networkPassphrase: this.networkPassphrase,
      })
        .addOperation(
          contract.call(
            'register_expiry_notification',
            new Address(adminAddress),
            fundId,
            fundName,
            expiresAt,
            notificationEmail
          )
        )
        .setTimeout(300)
        .build();

      transaction.sign(this.signingKey);
      const response = await this.server.submitTransaction(transaction);
      const transactionHash = this.getTransactionHash(response);
      const resolved = await this.resolveRegisterNotificationId(response, transactionHash, fundId);

      return {
        success: true,
        transactionHash,
        notificationId: resolved.notificationId,
        notificationIdSource: resolved.source,
      };
    } catch (error: any) {
      throw new Error(`Failed to register expiry notification: ${error.message}`);
    }
  }

  /**
   * Returns a notification candidate for each requested fund that expires
   * within `notificationThresholdDays`.
   *
   * Each fund is loaded from the configured `FundExpiryDataProvider` (by
   * default the contract's `get_fund` view). A fund is included only when all
   * of these hold:
   *
   * - it exists (missing funds are skipped, not an error);
   * - it has an expiry (`expiresAt > 0`); non-expiring funds are skipped;
   * - it has not expired yet (`expiresAt > now`); expired funds are skipped,
   *   since they are past notification and handled by `cleanup_expired_funds`;
   * - it expires within the threshold (`expiresAt - now <= threshold`,
   *   inclusive at the boundary);
   * - it is active and its status is `active` or `triggered`;
   * - it still has a positive available balance (`total - released`);
   * - it has not already been handled: no `sent` or `acknowledged` log exists
   *   in the notification store for it inside the current window
   *   (`sentAt >= expiresAt - threshold`).
   *
   * Duplicate ids are checked once, and results keep the order of `fundIds`.
   * Provider or store failures reject the whole call: an error is never
   * reported as "nothing expiring".
   */
  async checkExpiringFunds(fundIds: string[]): Promise<ExpiryNotification[]> {
    if (!Array.isArray(fundIds)) {
      throw new Error('Failed to check expiring funds: fundIds must be an array');
    }
    const currentTime = Math.floor(Date.now() / 1000);
    const thresholdSeconds = this.notificationConfig.notificationThresholdDays * SECONDS_PER_DAY;
    const uniqueIds = [...new Set(fundIds)];

    let records: (FundExpiryRecord | null)[];
    try {
      records = await Promise.all(
        uniqueIds.map(async (fundId) => {
          try {
            return await this.fundData.getFund(fundId);
          } catch (error: any) {
            throw new Error(`fund ${fundId}: ${error?.message ?? String(error)}`);
          }
        })
      );
    } catch (error: any) {
      throw new Error(`Failed to check expiring funds: ${error.message}`);
    }

    const expiring: ExpiryNotification[] = [];
    for (const record of records) {
      if (!record) continue; // missing fund
      const notification = this.toExpiryNotification(record, currentTime, thresholdSeconds);
      if (!notification) continue;

      let history: NotificationLog[];
      try {
        history = await this.store.getByFund(record.fundId);
      } catch (error: any) {
        throw new Error(
          `Failed to check expiring funds: notification history for fund ${record.fundId}: ${error.message}`
        );
      }
      const windowStart = record.expiresAt - thresholdSeconds;
      const handled = history.some(
        (log) => (log.status === 'sent' || log.status === 'acknowledged') && log.sentAt >= windowStart
      );
      if (!handled) expiring.push(notification);
    }
    return expiring;
  }

  /** Applies the inclusion rules documented on `checkExpiringFunds`. */
  private toExpiryNotification(
    record: FundExpiryRecord,
    currentTime: number,
    thresholdSeconds: number
  ): ExpiryNotification | null {
    const { expiresAt } = record;
    if (!Number.isFinite(expiresAt) || expiresAt <= 0) return null; // never expires
    const secondsLeft = expiresAt - currentTime;
    if (secondsLeft <= 0) return null; // already expired
    if (secondsLeft > thresholdSeconds) return null; // outside the window
    if (record.isActive === false) return null;
    if (record.status !== undefined && !NOTIFIABLE_FUND_STATUSES.has(record.status)) return null;

    const total = BigInt(record.totalAmount);
    const released = BigInt(record.releasedAmount);
    const available = total - released;
    if (available <= 0n) return null; // nothing left to act on

    return {
      id: `${record.fundId}_expiry_${expiresAt}`,
      fundId: record.fundId,
      fundName: record.fundName,
      expiresAt,
      daysUntilExpiry: Math.ceil(secondsLeft / SECONDS_PER_DAY),
      totalAmount: total.toString(),
      releasedAmount: released.toString(),
      availableAmount: available.toString(),
      adminAddress: record.adminAddress ?? this.signingKey.publicKey(),
      notificationSentAt: 0,
      notificationStatus: 'pending',
    };
  }

  /**
   * Sends expiry notifications to fund administrators and persists each log
   * record to the notification store so it is visible via `getNotificationHistory`.
   */
  async sendExpiryNotifications(
    notifications: ExpiryNotification[],
    channels: ('email' | 'sms' | 'webhook')[] = ['email']
  ): Promise<{ success: boolean; sentCount: number; failedCount: number; logs: NotificationLog[] }> {
    try {
      let sentCount = 0;
      let failedCount = 0;
      const logs: NotificationLog[] = [];

      for (const notification of notifications) {
        for (const channel of channels) {
          let log: NotificationLog;
          try {
            log = await this.sendNotificationViaChannel(notification, channel);
            if (log.status === 'sent') {
              sentCount++;
            } else {
              failedCount++;
            }
          } catch (error: any) {
            failedCount++;
            log = {
              id: `${notification.fundId}_${channel}_${Date.now()}`,
              fundId: notification.fundId,
              notificationType: channel as 'email' | 'sms' | 'webhook',
              recipient: notification.adminAddress,
              sentAt: Math.floor(Date.now() / 1000),
              status: 'failed',
              message: error.message,
              retryCount: 0,
            };
          }

          // Persist the log before collecting it; a store write failure
          // surfaces as an error rather than a silent data loss.
          await this.store.append(log);
          logs.push(log);
        }
      }

      return {
        success: failedCount === 0,
        sentCount,
        failedCount,
        logs,
      };
    } catch (error: any) {
      throw new Error(`Failed to send expiry notifications: ${error.message}`);
    }
  }

  /**
   * Sends notification via specific channel
   */
  private async sendNotificationViaChannel(
    notification: ExpiryNotification,
    channel: 'email' | 'sms' | 'webhook'
  ): Promise<NotificationLog> {
    const message = this.generateNotificationMessage(notification, channel);
    const timestamp = Math.floor(Date.now() / 1000);
    const logId = `${notification.fundId}_${channel}_${timestamp}`;

    // Simulate sending notification
    // In production, integrate with actual notification services
    let status: 'sent' | 'failed' | 'bounced' = 'sent';

    try {
      if (channel === 'email') {
        // Call email service
        // await sendEmail(notification.adminAddress, 'Fund Expiry Notification', message);
      } else if (channel === 'sms') {
        // Call SMS service
        // await sendSMS(notification.adminAddress, message);
      } else if (channel === 'webhook') {
        // Call webhook
        // await notifyWebhook(notification.adminAddress, message);
      }
    } catch (error) {
      status = 'failed';
    }

    return {
      id: logId,
      fundId: notification.fundId,
      notificationType: channel,
      recipient: notification.adminAddress,
      sentAt: timestamp,
      status,
      message,
      retryCount: 0,
    };
  }

  /**
   * Generates notification message with fund details
   */
  private generateNotificationMessage(
    notification: ExpiryNotification,
    channel: 'email' | 'sms' | 'webhook'
  ): string {
    const daysRemaining = notification.daysUntilExpiry;
    const fundName = notification.fundName;
    const availableAmount = notification.availableAmount;

    if (channel === 'email') {
      return `
        <h2>Fund Expiry Alert</h2>
        <p>The ${fundName} fund is expiring in ${daysRemaining} days.</p>
        <p><strong>Available Amount:</strong> ${availableAmount}</p>
        <p>Please take action to allocate remaining funds or request an extension.</p>
      `;
    } else if (channel === 'sms') {
      return `ALERT: ${fundName} expires in ${daysRemaining} days. Available: ${availableAmount}. Action required.`;
    } else {
      return JSON.stringify({
        fundId: notification.fundId,
        fundName,
        daysUntilExpiry: daysRemaining,
        availableAmount,
        message: `Fund expiry alert for ${fundName}`,
      });
    }
  }

  /**
   * Acknowledges expiry notification.
   *
   * @param notificationId - Contract-returned notification ID, or a correlation
   *   ID returned by `registerFundExpiryNotification` when the contract did not
   *   expose an ID.
   */
  async acknowledgeNotification(
    adminAddress: string,
    notificationId: string
  ): Promise<{ success: boolean; acknowledgedAt: number }> {
    this.assertNotificationId(notificationId, 'acknowledge notification');
    try {
      const sourceAccount = await this.server.loadAccount(adminAddress);
      const contract = new Contract(this.contractId) as any;

      const transaction = new TransactionBuilder(sourceAccount, {
        fee: BASE_FEE,
        networkPassphrase: this.networkPassphrase,
      })
        .addOperation(
          contract.call(
            'acknowledge_notification',
            new Address(adminAddress),
            notificationId
          )
        )
        .setTimeout(300)
        .build();

      transaction.sign(this.signingKey);
      await this.server.submitTransaction(transaction);

      return {
        success: true,
        acknowledgedAt: Math.floor(Date.now() / 1000),
      };
    } catch (error: any) {
      throw new Error(`Failed to acknowledge notification: ${error.message}`);
    }
  }

  /**
   * Returns all notification log records for `fundId`, ordered by `sentAt`
   * ascending (oldest first).
   *
   * - Returns an empty array when the fund has no history (not an error).
   * - Throws when the underlying store fails to read.
   */
  async getNotificationHistory(fundId: string): Promise<NotificationLog[]> {
    try {
      return await this.store.getByFund(fundId);
    } catch (error: any) {
      throw new Error(`Failed to retrieve notification history: ${error.message}`);
    }
  }

  /**
   * Updates notification configuration
   */
  async updateNotificationConfig(
    adminAddress: string,
    newConfig: ExpiryNotificationConfig
  ): Promise<{ success: boolean; updatedAt: number }> {
    try {
      this.notificationConfig = { ...this.notificationConfig, ...newConfig };
      return {
        success: true,
        updatedAt: Math.floor(Date.now() / 1000),
      };
    } catch (error: any) {
      throw new Error(`Failed to update notification config: ${error.message}`);
    }
  }

  /**
   * Disables notifications for a specific fund
   */
  async disableFundNotifications(
    adminAddress: string,
    fundId: string
  ): Promise<{ success: boolean; transactionHash: string }> {
    try {
      const sourceAccount = await this.server.loadAccount(adminAddress);
      const contract = new Contract(this.contractId) as any;

      const transaction = new TransactionBuilder(sourceAccount, {
        fee: BASE_FEE,
        networkPassphrase: this.networkPassphrase,
      })
        .addOperation(
          contract.call(
            'disable_fund_notifications',
            new Address(adminAddress),
            fundId
          )
        )
        .setTimeout(300)
        .build();

      transaction.sign(this.signingKey);
      const response = await this.server.submitTransaction(transaction);

      return {
        success: true,
        transactionHash: this.getTransactionHash(response),
      };
    } catch (error: any) {
      throw new Error(`Failed to disable fund notifications: ${error.message}`);
    }
  }

  private assertNotificationId(notificationId: string, operation: string): void {
    if (typeof notificationId !== 'string' || notificationId.trim().length === 0) {
      throw new Error(`Failed to ${operation}: notificationId is required`);
    }
  }

  private getTransactionHash(response: any): string {
    const hash = response?.hash ?? response?.id ?? response?.txHash;
    if (typeof hash !== 'string' || hash.trim().length === 0) {
      throw new Error('Transaction response did not include a transaction hash');
    }
    return hash;
  }

  private buildCorrelationNotificationId(transactionHash: string, fundId: string): string {
    return `tx:${transactionHash}:fund:${fundId}:notification-registration`;
  }

  private async resolveRegisterNotificationId(
    submitResponse: any,
    transactionHash: string,
    fundId: string
  ): Promise<{ notificationId: string; source: FundExpiryNotificationIdSource }> {
    const submitResult = this.readContractNotificationId(submitResponse);
    if (submitResult === undefined) {
      throw this.malformedContractResultError();
    }
    if (submitResult !== null) {
      return { notificationId: submitResult, source: 'contract' };
    }

    const confirmedResponse = await this.getConfirmedTransactionResponse(submitResponse, transactionHash);
    if (confirmedResponse) {
      const confirmedId = this.readContractNotificationId(confirmedResponse);
      if (confirmedId === undefined) {
        throw this.malformedContractResultError();
      }
      if (confirmedId !== null) {
        return { notificationId: confirmedId, source: 'contract' };
      }
    }

    // No contract-exposed ID found in confirmed/available result. Use a clearly named
    // correlation ID traceable to the submitted transaction hash.
    return {
      notificationId: this.buildCorrelationNotificationId(transactionHash, fundId),
      source: 'correlation',
    };
  }

  /**
   * Returns the decoded ID, `null` when the result contains no ID, and `undefined`
   * when a result was present but could not be parsed into an ID.
   */
  private readContractNotificationId(response: any): string | null | undefined {
    try {
      return this.extractContractNotificationId(response) ?? null;
    } catch {
      return undefined;
    }
  }

  private malformedContractResultError(): Error {
    return new Error('malformed contract result; notificationId could not be parsed');
  }

  private async getConfirmedTransactionResponse(
    submitResponse: any,
    transactionHash: string
  ): Promise<any | null> {
    if (this.hasResultPayload(submitResponse)) {
      return submitResponse;
    }

    const getTransaction = this.server?.getTransaction;
    if (typeof getTransaction !== 'function') {
      return null;
    }

    for (let attempt = 0; attempt < 5; attempt++) {
      let txResponse: any;
      try {
        txResponse = await getTransaction.call(this.server, transactionHash);
      } catch {
        return null;
      }

      const status = txResponse?.status;
      if (status === SorobanRpc.Api.GetTransactionStatus.SUCCESS) {
        return txResponse;
      }
      if (status === SorobanRpc.Api.GetTransactionStatus.FAILED) {
        throw new Error(`transaction ${transactionHash} failed on-chain`);
      }
      if (status !== SorobanRpc.Api.GetTransactionStatus.NOT_FOUND) {
        return txResponse;
      }

      await new Promise((resolve) => setTimeout(resolve, 250));
    }

    return null;
  }

  private hasResultPayload(response: any): boolean {
    return Boolean(
      response?.resultMetaXdr ??
        response?.result_meta_xdr ??
        response?.returnValue ??
        response?.result?.retval ??
        response?.resultXdr ??
        response?.result_xdr
    );
  }

  private extractContractNotificationId(response: any): string | undefined {
    const raw = this.extractRawContractReturnValue(response);
    if (raw === undefined) return undefined;
    return this.normalizeContractNotificationId(raw);
  }

  private extractRawContractReturnValue(response: any): unknown | undefined {
    if (!response) return undefined;

    if (response.returnValue !== undefined) return response.returnValue;

    const retval = response?.result?.retval;
    if (retval !== undefined) return retval;

    const meta = response?.resultMetaXdr ?? response?.result_meta_xdr;
    if (meta) {
      const extracted = this.extractReturnValueFromMeta(meta);
      if (extracted !== undefined) return extracted;
    }

    const resultXdr = response?.resultXdr ?? response?.result_xdr;
    if (resultXdr && typeof resultXdr?.result === 'function') {
      try {
        // Horizon/Soroban transaction result shape: result().value() may contain retval.
        const txResult = resultXdr.result();
        const value = txResult?.value?.();
        if (Array.isArray(value) && value.length > 0) {
          const first = value[0];
          const opRet = typeof first?.tr === 'function' ? first.tr() : undefined;
          const invokeRet = typeof opRet?.value === 'function' ? opRet.value() : undefined;
          const maybeRetval = typeof invokeRet?.value === 'function' ? invokeRet.value() : undefined;
          if (maybeRetval !== undefined) return maybeRetval;
        }
      } catch {
        throw new Error('MALFORMED_NOTIFICATION_ID');
      }
    }

    return undefined;
  }

  private extractReturnValueFromMeta(meta: any): unknown | undefined {
    let decodeAttempted = false;
    let decodeFailed = false;
    try {
      const sorobanMeta =
        typeof meta?.v3 === 'function' ? meta.v3()?.sorobanMeta?.() : meta?.v3?.sorobanMeta;
      const returnValue =
        typeof sorobanMeta?.returnValue === 'function'
          ? sorobanMeta.returnValue()
          : sorobanMeta?.returnValue;
      if (returnValue !== undefined && returnValue !== null) {
        decodeAttempted = true;
        return scValToNative(returnValue);
      }
    } catch {
      decodeFailed = true;
    }

    // Some server mocks/providers expose already-decoded return_value.
    const decoded = meta?.returnValue ?? meta?.return_value ?? meta?.v3?.soroban_meta?.return_value;
    if (decoded !== undefined) return decoded;
    if (decodeAttempted && decodeFailed) {
      throw new Error('MALFORMED_NOTIFICATION_ID');
    }
    return undefined;
  }

  private normalizeContractNotificationId(raw: unknown): string | undefined {
    let value: unknown = raw;
    if (value && typeof value === 'object' && typeof (value as any)._switch === 'function') {
      try {
        value = scValToNative(value as any);
      } catch {
        throw new Error('MALFORMED_NOTIFICATION_ID');
      }
    }

    if (value === null || value === undefined) return undefined;

    if (typeof value === 'string') {
      const trimmed = value.trim();
      if (!trimmed) throw new Error('MALFORMED_NOTIFICATION_ID');
      return trimmed;
    }

    if (typeof value === 'number' || typeof value === 'bigint') {
      const text = String(value);
      if (!text || text === 'NaN') throw new Error('MALFORMED_NOTIFICATION_ID');
      return text;
    }

    if (Array.isArray(value)) {
      if (value.length === 0) return undefined;
      if (value.length === 1) return this.normalizeContractNotificationId(value[0]);
      throw new Error('MALFORMED_NOTIFICATION_ID');
    }

    if (typeof value === 'object') {
      const obj = value as Record<string, unknown>;
      const candidate =
        obj.notificationId ??
        obj.notification_id ??
        obj.id ??
        obj.value;
      if (candidate !== undefined) {
        return this.normalizeContractNotificationId(candidate);
      }
      throw new Error('MALFORMED_NOTIFICATION_ID');
    }

    throw new Error('MALFORMED_NOTIFICATION_ID');
  }
}
