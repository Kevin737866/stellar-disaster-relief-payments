import { Keypair } from 'stellar-sdk';
import { FundExpiryNotificationsClient } from './fundExpiryNotifications';

const mockLoadAccount = jest.fn();
const mockSubmitTransaction = jest.fn();
const mockGetTransaction = jest.fn();
const mockSign = jest.fn();
const mockBuild = jest.fn();
const mockSetTimeout = jest.fn();
const mockAddOperation = jest.fn();
const mockContractCall = jest.fn();

const mockServer = {
  loadAccount: mockLoadAccount,
  submitTransaction: mockSubmitTransaction,
  getTransaction: mockGetTransaction,
};

jest.mock('stellar-sdk', () => {
  const actual = jest.requireActual('stellar-sdk');
  return {
    ...actual,
    TransactionBuilder: jest.fn().mockImplementation(() => ({
      addOperation: mockAddOperation.mockReturnThis(),
      setTimeout: mockSetTimeout.mockReturnThis(),
      build: mockBuild.mockReturnValue({ sign: mockSign }),
    })),
    Contract: jest.fn().mockImplementation(() => ({
      call: mockContractCall.mockReturnValue({}),
    })),
    Address: jest.fn().mockImplementation((addr: string) => ({
      toScVal: () => addr,
      toString: () => addr,
    })),
    scValToNative: jest.fn((v: any) => v),
  };
});

describe('FundExpiryNotificationsClient.registerFundExpiryNotification', () => {
  const signingKey = Keypair.random();
  const adminAddress = Keypair.random().publicKey();
  const fundId = 'fund-123';
  const fundName = 'Emergency Fund';
  const expiresAt = 1_900_000_000;
  const notificationEmail = 'admin@example.com';
  const txHash = 'abc123txhash';

  let client: FundExpiryNotificationsClient;

  beforeEach(() => {
    jest.clearAllMocks();
    mockLoadAccount.mockResolvedValue({ id: adminAddress, sequence: '1' });
    mockAddOperation.mockReturnThis();
    mockSetTimeout.mockReturnThis();
    mockBuild.mockReturnValue({ sign: mockSign });
    mockGetTransaction.mockResolvedValue({ status: 'NOT_FOUND' });

    client = new FundExpiryNotificationsClient(
      'CCONTRACTID',
      signingKey,
      mockServer as any,
      { notificationThresholdDays: 7, enableAutoNotifications: true },
      'Test SDF Network ; September 2015'
    );
  });

  test('returns contract-returned notification ID when present in confirmed result', async () => {
    mockSubmitTransaction.mockResolvedValue({
      hash: txHash,
      status: 'SUCCESS',
      returnValue: 'notif-001',
    });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result).toEqual({
      success: true,
      transactionHash: txHash,
      notificationId: 'notif-001',
      notificationIdSource: 'contract',
    });
    expect(mockSubmitTransaction).toHaveBeenCalledTimes(1);
  });

  test('decodes contract notification ID from resultMetaXdr when submit response has no returnValue', async () => {
    const { scValToNative } = jest.requireMock('stellar-sdk') as { scValToNative: jest.Mock };
    scValToNative.mockReturnValueOnce('notif-meta-42');

    mockSubmitTransaction.mockResolvedValue({ hash: txHash, status: 'PENDING' });
    mockGetTransaction.mockResolvedValue({
      status: 'SUCCESS',
      resultMetaXdr: {
        v3: () => ({
          sorobanMeta: () => ({
            returnValue: () => ({ mock: 'scval' }),
          }),
        }),
      },
    });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result.notificationId).toBe('notif-meta-42');
    expect(result.notificationIdSource).toBe('contract');
    expect(result.transactionHash).toBe(txHash);
    expect(mockGetTransaction).toHaveBeenCalled();
  });

  test('falls back to transaction-hash correlation ID when contract exposes no notification ID', async () => {
    mockSubmitTransaction.mockResolvedValue({ hash: txHash, status: 'SUCCESS' });
    mockGetTransaction.mockResolvedValue({ status: 'SUCCESS' });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result.success).toBe(true);
    expect(result.transactionHash).toBe(txHash);
    expect(result.notificationIdSource).toBe('correlation');
    expect(result.notificationId).toBe(`tx:${txHash}:fund:${fundId}:notification-registration`);
    expect(result.notificationId).not.toContain('_expiry_');
  });

  test('falls back to correlation ID when getTransaction is unavailable but tx hash is confirmed in submit response', async () => {
    const serverWithoutGetTx = {
      loadAccount: mockLoadAccount,
      submitTransaction: mockSubmitTransaction,
    };
    client = new FundExpiryNotificationsClient(
      'CCONTRACTID',
      signingKey,
      serverWithoutGetTx as any,
      { notificationThresholdDays: 7, enableAutoNotifications: true },
      'Test SDF Network ; September 2015'
    );

    mockSubmitTransaction.mockResolvedValue({ hash: txHash });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result.notificationIdSource).toBe('correlation');
    expect(result.notificationId).toContain(txHash);
  });

  test('throws on malformed contract result and does not return success-shaped unrelated identifier', async () => {
    mockSubmitTransaction.mockResolvedValue({
      hash: txHash,
      status: 'SUCCESS',
      returnValue: { unexpected: 'object' },
    });

    await expect(
      client.registerFundExpiryNotification(adminAddress, fundId, fundName, expiresAt, notificationEmail)
    ).rejects.toThrow(/malformed contract result/i);

    await expect(
      client.registerFundExpiryNotification(adminAddress, fundId, fundName, expiresAt, notificationEmail)
    ).rejects.not.toMatchObject({ notificationId: expect.any(String) });
  });

  test('throws when confirmed transaction lookup reports FAILED', async () => {
    mockSubmitTransaction.mockResolvedValue({ hash: txHash, status: 'PENDING' });
    mockGetTransaction.mockResolvedValue({ status: 'FAILED' });

    await expect(
      client.registerFundExpiryNotification(adminAddress, fundId, fundName, expiresAt, notificationEmail)
    ).rejects.toThrow(/failed on-chain/i);
  });

  test('decodes a named notification ID from result.retval', async () => {
    mockSubmitTransaction.mockResolvedValue({
      hash: txHash,
      status: 'SUCCESS',
      result: { retval: { notification_id: 'notif-retval-7' } },
    });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result.notificationId).toBe('notif-retval-7');
    expect(result.notificationIdSource).toBe('contract');
  });

  test('uses a correlation ID when the confirmed result has no notification data', async () => {
    mockSubmitTransaction.mockResolvedValue({ hash: txHash, status: 'PENDING' });
    mockGetTransaction.mockResolvedValue({ status: 'SUCCESS', returnValue: null });

    const result = await client.registerFundExpiryNotification(
      adminAddress,
      fundId,
      fundName,
      expiresAt,
      notificationEmail
    );

    expect(result.notificationIdSource).toBe('correlation');
    expect(result.notificationId).toContain(txHash);
  });

  test('throws when result decoding fails instead of returning a correlation ID', async () => {
    const { scValToNative } = jest.requireMock('stellar-sdk') as { scValToNative: jest.Mock };
    scValToNative.mockImplementationOnce(() => {
      throw new Error('invalid xdr');
    });
    mockSubmitTransaction.mockResolvedValue({ hash: txHash, status: 'PENDING' });
    mockGetTransaction.mockResolvedValue({
      status: 'SUCCESS',
      resultMetaXdr: {
        v3: () => ({
          sorobanMeta: () => ({
            returnValue: () => ({ mock: 'scval' }),
          }),
        }),
      },
    });

    await expect(
      client.registerFundExpiryNotification(adminAddress, fundId, fundName, expiresAt, notificationEmail)
    ).rejects.toThrow(/malformed contract result/i);
  });

  test('throws when transaction response has no transaction hash', async () => {
    mockSubmitTransaction.mockResolvedValue({ status: 'SUCCESS', returnValue: 'notif-1' });

    await expect(
      client.registerFundExpiryNotification(adminAddress, fundId, fundName, expiresAt, notificationEmail)
    ).rejects.toThrow(/transaction hash/i);
  });
});

describe('FundExpiryNotificationsClient acknowledgement/history ID usage', () => {
  const signingKey = Keypair.random();
  const adminAddress = Keypair.random().publicKey();

  beforeEach(() => {
    jest.clearAllMocks();
    mockLoadAccount.mockResolvedValue({ id: adminAddress, sequence: '1' });
    mockAddOperation.mockReturnThis();
    mockSetTimeout.mockReturnThis();
    mockBuild.mockReturnValue({ sign: mockSign });
  });

  test('acknowledgeNotification accepts contract-returned ID', async () => {
    mockSubmitTransaction.mockResolvedValue({ hash: 'ack-hash' });
    const client = new FundExpiryNotificationsClient('CCONTRACTID', signingKey, mockServer as any);

    const result = await client.acknowledgeNotification(adminAddress, 'notif-001');

    expect(result.success).toBe(true);
    expect(typeof result.acknowledgedAt).toBe('number');
    expect(mockContractCall).toHaveBeenCalledWith(
      'acknowledge_notification',
      expect.anything(),
      'notif-001'
    );
  });

  test('acknowledgeNotification accepts correlation ID returned by register fallback', async () => {
    mockSubmitTransaction.mockResolvedValue({ hash: 'ack-hash' });
    const client = new FundExpiryNotificationsClient('CCONTRACTID', signingKey, mockServer as any);
    const correlationId = 'tx:abc123txhash:fund:fund-123:notification-registration';

    await client.acknowledgeNotification(adminAddress, correlationId);

    expect(mockContractCall).toHaveBeenCalledWith(
      'acknowledge_notification',
      expect.anything(),
      correlationId
    );
  });

  test('acknowledgeNotification rejects empty notificationId', async () => {
    const client = new FundExpiryNotificationsClient('CCONTRACTID', signingKey, mockServer as any);

    await expect(client.acknowledgeNotification(adminAddress, '')).rejects.toThrow(/notificationId is required/);
    expect(mockSubmitTransaction).not.toHaveBeenCalled();
  });

  test('getNotificationHistory remains fund-scoped', async () => {
    const client = new FundExpiryNotificationsClient('CCONTRACTID', signingKey, mockServer as any);
    const logs = await client.getNotificationHistory('fund-123');
    expect(logs).toEqual([]);
  });

  test('acknowledgeNotification accepts the identifier returned by registration', async () => {
    const client = new FundExpiryNotificationsClient('CCONTRACTID', signingKey, mockServer as any);
    mockGetTransaction.mockResolvedValue({ status: 'SUCCESS' });
    mockSubmitTransaction.mockResolvedValueOnce({ hash: 'register-hash', status: 'SUCCESS' });

    const registered = await client.registerFundExpiryNotification(
      adminAddress,
      'fund-123',
      'Emergency Fund',
      1_900_000_000,
      'admin@example.com'
    );

    mockSubmitTransaction.mockResolvedValueOnce({ hash: 'ack-hash' });
    await client.acknowledgeNotification(adminAddress, registered.notificationId);

    expect(registered.notificationIdSource).toBe('correlation');
    expect(mockContractCall).toHaveBeenLastCalledWith(
      'acknowledge_notification',
      expect.anything(),
      registered.notificationId
    );
/**
 * Tests for fundExpiryNotifications.ts
 *
 * Coverage:
 *   - InMemoryNotificationStore: append, getByFund ordering and fund scoping
 *   - FundExpiryNotificationsClient.getNotificationHistory:
 *       persisted records returned, empty list for unknown fund,
 *       store errors surfaced, fund scoping, stable ordering
 *   - FundExpiryNotificationsClient.sendExpiryNotifications:
 *       all delivery statuses (sent, failed, bounced) persisted and retrievable
 */

import {
  FundExpiryNotificationsClient,
  InMemoryNotificationStore,
  NotificationLog,
  NotificationStore,
  ExpiryNotification,
} from './fundExpiryNotifications';
import { Keypair, Networks } from 'stellar-sdk';

// ---------------------------------------------------------------------------
// Shared fixtures
// ---------------------------------------------------------------------------

const FUND_A = 'fund-hurricane-2024';
const FUND_B = 'fund-earthquake-2024';

function makeLog(overrides: Partial<NotificationLog> = {}): NotificationLog {
  return {
    id: `log-${Math.random().toString(36).slice(2)}`,
    fundId: FUND_A,
    notificationType: 'email',
    recipient: 'admin@example.org',
    sentAt: 1_000_000,
    status: 'sent',
    message: 'Fund expiry alert',
    retryCount: 0,
    ...overrides,
  };
}

/** Build a minimal ExpiryNotification for use with sendExpiryNotifications. */
function makeExpiryNotification(fundId: string, overrides: Partial<ExpiryNotification> = {}): ExpiryNotification {
  return {
    id: `notif-${fundId}`,
    fundId,
    fundName: 'Test Fund',
    expiresAt: Math.floor(Date.now() / 1000) + 7 * 86400,
    daysUntilExpiry: 7,
    totalAmount: '100000',
    releasedAmount: '20000',
    availableAmount: '80000',
    adminAddress: 'admin@example.org',
    notificationSentAt: Math.floor(Date.now() / 1000),
    notificationStatus: 'pending',
    ...overrides,
  };
}

/** Build a client backed by a provided store; server stubs are no-ops. */
function makeClient(store: NotificationStore): FundExpiryNotificationsClient {
  const signingKey = Keypair.random();
  const mockServer = {
    loadAccount: jest.fn(),
    submitTransaction: jest.fn(),
  };
  return new FundExpiryNotificationsClient(
    'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4',
    signingKey,
    mockServer,
    { notificationThresholdDays: 7, enableAutoNotifications: true },
    Networks.TESTNET,
    store
  );
}

// ---------------------------------------------------------------------------
// InMemoryNotificationStore
// ---------------------------------------------------------------------------

describe('InMemoryNotificationStore', () => {
  describe('getByFund on an empty store', () => {
    it('returns an empty array for a fund with no records', async () => {
      const store = new InMemoryNotificationStore();
      expect(await store.getByFund(FUND_A)).toEqual([]);
    });
  });

  describe('append and getByFund', () => {
    it('returns a record after it is appended', async () => {
      const store = new InMemoryNotificationStore();
      const log = makeLog({ fundId: FUND_A });
      await store.append(log);
      const result = await store.getByFund(FUND_A);
      expect(result).toHaveLength(1);
      expect(result[0]).toEqual(log);
    });

    it('returns all records for a fund in sentAt ascending order', async () => {
      const store = new InMemoryNotificationStore();
      // Insert out of order intentionally
      const third = makeLog({ fundId: FUND_A, sentAt: 3_000_000 });
      const first  = makeLog({ fundId: FUND_A, sentAt: 1_000_000 });
      const second = makeLog({ fundId: FUND_A, sentAt: 2_000_000 });
      await store.append(third);
      await store.append(first);
      await store.append(second);

      const result = await store.getByFund(FUND_A);
      expect(result.map(r => r.sentAt)).toEqual([1_000_000, 2_000_000, 3_000_000]);
    });

    it('returns records with equal sentAt in stable insertion order', async () => {
      const store = new InMemoryNotificationStore();
      const a = makeLog({ fundId: FUND_A, sentAt: 1_000_000, id: 'a' });
      const b = makeLog({ fundId: FUND_A, sentAt: 1_000_000, id: 'b' });
      await store.append(a);
      await store.append(b);

      const result = await store.getByFund(FUND_A);
      expect(result.map(r => r.id)).toEqual(['a', 'b']);
    });
  });

  describe('fund scoping', () => {
    it('does not return records belonging to a different fund', async () => {
      const store = new InMemoryNotificationStore();
      await store.append(makeLog({ fundId: FUND_A }));
      await store.append(makeLog({ fundId: FUND_B }));

      const resultA = await store.getByFund(FUND_A);
      const resultB = await store.getByFund(FUND_B);

      expect(resultA).toHaveLength(1);
      expect(resultA[0].fundId).toBe(FUND_A);

      expect(resultB).toHaveLength(1);
      expect(resultB[0].fundId).toBe(FUND_B);
    });

    it('records for fund B are not polluted by appends to fund A', async () => {
      const store = new InMemoryNotificationStore();
      for (let i = 0; i < 5; i++) {
        await store.append(makeLog({ fundId: FUND_A, sentAt: i }));
      }
      expect(await store.getByFund(FUND_B)).toEqual([]);
    });
  });

  describe('all statuses', () => {
    it('stores and retrieves sent, failed, bounced, and acknowledged records', async () => {
      const store = new InMemoryNotificationStore();
      const statuses = ['sent', 'failed', 'bounced', 'acknowledged'] as const;
      for (const status of statuses) {
        await store.append(makeLog({ fundId: FUND_A, status, sentAt: statuses.indexOf(status) }));
      }

      const result = await store.getByFund(FUND_A);
      expect(result.map(r => r.status)).toEqual(['sent', 'failed', 'bounced', 'acknowledged']);
    });
  });
});

// ---------------------------------------------------------------------------
// FundExpiryNotificationsClient.getNotificationHistory
// ---------------------------------------------------------------------------

describe('FundExpiryNotificationsClient.getNotificationHistory', () => {
  describe('empty history', () => {
    it('returns an empty array for a fund with no prior deliveries', async () => {
      const client = makeClient(new InMemoryNotificationStore());
      expect(await client.getNotificationHistory(FUND_A)).toEqual([]);
    });
  });

  describe('persisted records returned', () => {
    it('returns a record that was directly appended to the store', async () => {
      const store = new InMemoryNotificationStore();
      const log = makeLog({ fundId: FUND_A, sentAt: 1_000_000 });
      await store.append(log);

      const client = makeClient(store);
      const history = await client.getNotificationHistory(FUND_A);
      expect(history).toHaveLength(1);
      expect(history[0]).toEqual(log);
    });

    it('returns multiple records in sentAt ascending order', async () => {
      const store = new InMemoryNotificationStore();
      await store.append(makeLog({ fundId: FUND_A, sentAt: 300 }));
      await store.append(makeLog({ fundId: FUND_A, sentAt: 100 }));
      await store.append(makeLog({ fundId: FUND_A, sentAt: 200 }));

      const client = makeClient(store);
      const history = await client.getNotificationHistory(FUND_A);
      expect(history.map(r => r.sentAt)).toEqual([100, 200, 300]);
    });
  });

  describe('fund scoping', () => {
    it('returns only records for the requested fund', async () => {
      const store = new InMemoryNotificationStore();
      await store.append(makeLog({ fundId: FUND_A, id: 'a' }));
      await store.append(makeLog({ fundId: FUND_B, id: 'b' }));

      const client = makeClient(store);
      const historyA = await client.getNotificationHistory(FUND_A);
      expect(historyA).toHaveLength(1);
      expect(historyA[0].id).toBe('a');

      const historyB = await client.getNotificationHistory(FUND_B);
      expect(historyB).toHaveLength(1);
      expect(historyB[0].id).toBe('b');
    });
  });

  describe('all delivery statuses', () => {
    it('returns sent, failed, bounced, and acknowledged records for the fund', async () => {
      const store = new InMemoryNotificationStore();
      await store.append(makeLog({ fundId: FUND_A, status: 'sent',         sentAt: 1 }));
      await store.append(makeLog({ fundId: FUND_A, status: 'failed',       sentAt: 2 }));
      await store.append(makeLog({ fundId: FUND_A, status: 'bounced',      sentAt: 3 }));
      await store.append(makeLog({ fundId: FUND_A, status: 'acknowledged', sentAt: 4 }));

      const client = makeClient(store);
      const history = await client.getNotificationHistory(FUND_A);
      expect(history.map(r => r.status)).toEqual(['sent', 'failed', 'bounced', 'acknowledged']);
    });
  });

  describe('store errors surfaced', () => {
    it('throws an error when the store read fails', async () => {
      const faultyStore: NotificationStore = {
        append: jest.fn(),
        getByFund: jest.fn(async () => { throw new Error('DB connection lost'); }),
      };

      const client = makeClient(faultyStore);
      await expect(client.getNotificationHistory(FUND_A)).rejects.toThrow(
        'Failed to retrieve notification history'
      );
    });

    it('error message includes the original store error reason', async () => {
      const faultyStore: NotificationStore = {
        append: jest.fn(),
        getByFund: jest.fn(async () => { throw new Error('timeout after 5s'); }),
      };

      const client = makeClient(faultyStore);
      await expect(client.getNotificationHistory(FUND_A)).rejects.toThrow('timeout after 5s');
    });
  });
});

// ---------------------------------------------------------------------------
// FundExpiryNotificationsClient.sendExpiryNotifications — persistence
// ---------------------------------------------------------------------------

describe('FundExpiryNotificationsClient.sendExpiryNotifications — persistence', () => {
  describe('sent notifications persisted', () => {
    it('persists one log per channel per notification', async () => {
      const store = new InMemoryNotificationStore();
      const client = makeClient(store);

      await client.sendExpiryNotifications(
        [makeExpiryNotification(FUND_A)],
        ['email', 'sms']
      );

      const history = await client.getNotificationHistory(FUND_A);
      expect(history).toHaveLength(2);
      expect(history.map(r => r.notificationType).sort()).toEqual(['email', 'sms']);
    });

    it('records for two different funds are stored independently', async () => {
      const store = new InMemoryNotificationStore();
      const client = makeClient(store);

      await client.sendExpiryNotifications(
        [makeExpiryNotification(FUND_A), makeExpiryNotification(FUND_B)],
        ['email']
      );

      expect(await client.getNotificationHistory(FUND_A)).toHaveLength(1);
      expect(await client.getNotificationHistory(FUND_B)).toHaveLength(1);
    });

    it('all persisted logs carry the correct fundId', async () => {
      const store = new InMemoryNotificationStore();
      const client = makeClient(store);

      await client.sendExpiryNotifications([makeExpiryNotification(FUND_A)], ['email']);

      const history = await client.getNotificationHistory(FUND_A);
      expect(history.every(r => r.fundId === FUND_A)).toBe(true);
    });
  });

  describe('failed delivery persisted', () => {
    it('persists a failed log when sendNotificationViaChannel throws', async () => {
      // Simulate a channel send failure by injecting a store that records
      // whatever sendExpiryNotifications writes; a "failed" record arrives
      // when the internal send throws.
      const logs: NotificationLog[] = [];
      const capturingStore: NotificationStore = {
        append: jest.fn(async (log: NotificationLog) => { logs.push(log); }),
        getByFund: jest.fn(async () => logs.filter(l => l.fundId === FUND_A)),
      };

      // Monkey-patch to trigger the catch branch inside sendExpiryNotifications.
      // We replace sendNotificationViaChannel on the prototype temporarily.
      const proto = FundExpiryNotificationsClient.prototype as any;
      const original = proto.sendNotificationViaChannel;
      proto.sendNotificationViaChannel = jest.fn(async () => {
        throw new Error('SMTP server unreachable');
      });

      const client = makeClient(capturingStore);
      const result = await client.sendExpiryNotifications(
        [makeExpiryNotification(FUND_A)],
        ['email']
      );

      proto.sendNotificationViaChannel = original;

      expect(result.failedCount).toBe(1);
      expect(result.sentCount).toBe(0);
      const history = await client.getNotificationHistory(FUND_A);
      expect(history).toHaveLength(1);
      expect(history[0].status).toBe('failed');
    });
  });

  describe('store write failure surfaced', () => {
    it('throws when the store fails to persist a log', async () => {
      const faultyStore: NotificationStore = {
        append: jest.fn(async () => { throw new Error('disk full'); }),
        getByFund: jest.fn(async () => []),
      };

      const client = makeClient(faultyStore);
      await expect(
        client.sendExpiryNotifications([makeExpiryNotification(FUND_A)], ['email'])
      ).rejects.toThrow();
    });
  });
});
