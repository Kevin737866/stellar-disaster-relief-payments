import { Keypair } from 'stellar-sdk';
import {
  ContractFundExpiryDataProvider,
  FundExpiryDataProvider,
  FundExpiryNotificationsClient,
  FundExpiryRecord,
  InMemoryNotificationStore,
  NotificationLog,
  NotificationStore,
} from './fundExpiryNotifications';

const mockContractCall = jest.fn();

jest.mock('stellar-sdk', () => {
  const actual = jest.requireActual('stellar-sdk');
  return {
    ...actual,
    TransactionBuilder: jest.fn().mockImplementation(() => ({
      addOperation: jest.fn().mockReturnThis(),
      setTimeout: jest.fn().mockReturnThis(),
      build: jest.fn().mockReturnValue({ sign: jest.fn() }),
    })),
    Contract: jest.fn().mockImplementation(() => ({
      call: mockContractCall.mockReturnValue({}),
    })),
    Account: jest.fn().mockImplementation((id: string, seq: string) => ({ id, seq })),
    nativeToScVal: jest.fn((v: any) => v),
    scValToNative: jest.fn((v: any) => v),
  };
});

const DAY = 24 * 60 * 60;
const NOW = 1_900_000_000; // unix seconds
const THRESHOLD_DAYS = 7;

function fund(overrides: Partial<FundExpiryRecord> & { fundId: string }): FundExpiryRecord {
  return {
    fundName: `Fund ${overrides.fundId}`,
    expiresAt: NOW + 3 * DAY,
    totalAmount: '1000',
    releasedAmount: '250',
    isActive: true,
    status: 'active',
    ...overrides,
  };
}

function providerOf(records: FundExpiryRecord[]): FundExpiryDataProvider & { getFund: jest.Mock } {
  const byId = new Map(records.map((r) => [r.fundId, r]));
  return { getFund: jest.fn(async (id: string) => byId.get(id) ?? null) };
}

function makeClient(
  provider: FundExpiryDataProvider,
  store: NotificationStore = new InMemoryNotificationStore()
) {
  return new FundExpiryNotificationsClient(
    'CCONTRACTID',
    Keypair.random(),
    {},
    { notificationThresholdDays: THRESHOLD_DAYS, enableAutoNotifications: true },
    'Test SDF Network ; September 2015',
    store,
    provider
  );
}

function sentLog(fundId: string, sentAt: number, status: NotificationLog['status'] = 'sent'): NotificationLog {
  return {
    id: `${fundId}_email_${sentAt}`,
    fundId,
    notificationType: 'email',
    recipient: 'admin',
    sentAt,
    status,
    message: 'expiry alert',
    retryCount: 0,
  };
}

beforeEach(() => {
  jest.spyOn(Date, 'now').mockReturnValue(NOW * 1000);
});

afterEach(() => {
  jest.restoreAllMocks();
});

describe('checkExpiringFunds: data loading', () => {
  it('queries the provider for each requested fund and builds a notification', async () => {
    const provider = providerOf([fund({ fundId: 'a', adminAddress: 'GADMIN' })]);
    const result = await makeClient(provider).checkExpiringFunds(['a']);

    expect(provider.getFund).toHaveBeenCalledWith('a');
    expect(result).toEqual([
      {
        id: `a_expiry_${NOW + 3 * DAY}`,
        fundId: 'a',
        fundName: 'Fund a',
        expiresAt: NOW + 3 * DAY,
        daysUntilExpiry: 3,
        totalAmount: '1000',
        releasedAmount: '250',
        availableAmount: '750',
        adminAddress: 'GADMIN',
        notificationSentAt: 0,
        notificationStatus: 'pending',
      },
    ]);
  });

  it('no longer returns an empty list when funds are expiring', async () => {
    const provider = providerOf([fund({ fundId: 'a' }), fund({ fundId: 'b' })]);
    expect(await makeClient(provider).checkExpiringFunds(['a', 'b'])).toHaveLength(2);
  });

  it('defaults adminAddress to the signing key when the provider has none', async () => {
    const signingKey = Keypair.random();
    const client = new FundExpiryNotificationsClient(
      'CCONTRACTID',
      signingKey,
      {},
      { notificationThresholdDays: THRESHOLD_DAYS, enableAutoNotifications: true },
      'Test SDF Network ; September 2015',
      new InMemoryNotificationStore(),
      providerOf([fund({ fundId: 'a' })])
    );
    const [n] = await client.checkExpiringFunds(['a']);
    expect(n.adminAddress).toBe(signingKey.publicKey());
  });

  it('returns only requested funds, in request order, checking duplicates once', async () => {
    const provider = providerOf([fund({ fundId: 'a' }), fund({ fundId: 'b' }), fund({ fundId: 'c' })]);
    const result = await makeClient(provider).checkExpiringFunds(['c', 'a', 'c']);

    expect(result.map((n) => n.fundId)).toEqual(['c', 'a']);
    expect(provider.getFund).toHaveBeenCalledTimes(2);
    expect(provider.getFund).not.toHaveBeenCalledWith('b');
  });

  it('returns an empty list for an empty request without querying', async () => {
    const provider = providerOf([fund({ fundId: 'a' })]);
    expect(await makeClient(provider).checkExpiringFunds([])).toEqual([]);
    expect(provider.getFund).not.toHaveBeenCalled();
  });

  it('rejects a non-array input', async () => {
    await expect(makeClient(providerOf([])).checkExpiringFunds('a' as any)).rejects.toThrow(
      'fundIds must be an array'
    );
  });
});

describe('checkExpiringFunds: threshold boundaries', () => {
  const thresholdSeconds = THRESHOLD_DAYS * DAY;

  it('includes a fund expiring exactly at the threshold', async () => {
    const provider = providerOf([fund({ fundId: 'edge', expiresAt: NOW + thresholdSeconds })]);
    const [n] = await makeClient(provider).checkExpiringFunds(['edge']);
    expect(n.daysUntilExpiry).toBe(THRESHOLD_DAYS);
  });

  it('excludes a fund expiring one second past the threshold', async () => {
    const provider = providerOf([fund({ fundId: 'late', expiresAt: NOW + thresholdSeconds + 1 })]);
    expect(await makeClient(provider).checkExpiringFunds(['late'])).toEqual([]);
  });

  it('includes a fund expiring one second from now, rounding days up', async () => {
    const provider = providerOf([fund({ fundId: 'soon', expiresAt: NOW + 1 })]);
    const [n] = await makeClient(provider).checkExpiringFunds(['soon']);
    expect(n.daysUntilExpiry).toBe(1);
  });

  it('excludes a fund expiring exactly now and an already expired fund', async () => {
    const provider = providerOf([
      fund({ fundId: 'now', expiresAt: NOW }),
      fund({ fundId: 'past', expiresAt: NOW - DAY }),
    ]);
    expect(await makeClient(provider).checkExpiringFunds(['now', 'past'])).toEqual([]);
  });

  it('respects an updated threshold', async () => {
    const provider = providerOf([fund({ fundId: 'a', expiresAt: NOW + 10 * DAY })]);
    const client = makeClient(provider);
    expect(await client.checkExpiringFunds(['a'])).toEqual([]);
    await client.updateNotificationConfig('GADMIN', { notificationThresholdDays: 14, enableAutoNotifications: true });
    expect(await client.checkExpiringFunds(['a'])).toHaveLength(1);
  });
});

describe('checkExpiringFunds: documented exclusion rules', () => {
  it('skips missing funds without failing the rest', async () => {
    const provider = providerOf([fund({ fundId: 'a' })]);
    const result = await makeClient(provider).checkExpiringFunds(['missing', 'a']);
    expect(result.map((n) => n.fundId)).toEqual(['a']);
  });

  it('skips non-expiring funds (expiresAt 0, negative or non-finite)', async () => {
    const provider = providerOf([
      fund({ fundId: 'zero', expiresAt: 0 }),
      fund({ fundId: 'neg', expiresAt: -1 }),
      fund({ fundId: 'nan', expiresAt: Number.NaN }),
    ]);
    expect(await makeClient(provider).checkExpiringFunds(['zero', 'neg', 'nan'])).toEqual([]);
  });

  it('skips inactive funds and funds in a terminal status', async () => {
    const provider = providerOf([
      fund({ fundId: 'inactive', isActive: false }),
      fund({ fundId: 'released', status: 'released' }),
      fund({ fundId: 'recalled', status: 'recalled' }),
      fund({ fundId: 'archived', status: 'archived' }),
      fund({ fundId: 'expired', status: 'expired' }),
      fund({ fundId: 'triggered', status: 'triggered' }),
    ]);
    const result = await makeClient(provider).checkExpiringFunds([
      'inactive',
      'released',
      'recalled',
      'archived',
      'expired',
      'triggered',
    ]);
    expect(result.map((n) => n.fundId)).toEqual(['triggered']);
  });

  it('skips funds with no available balance', async () => {
    const provider = providerOf([
      fund({ fundId: 'spent', totalAmount: '1000', releasedAmount: '1000' }),
      fund({ fundId: 'big', totalAmount: '90071992547409930', releasedAmount: '1' }),
    ]);
    const result = await makeClient(provider).checkExpiringFunds(['spent', 'big']);
    expect(result.map((n) => [n.fundId, n.availableAmount])).toEqual([['big', '90071992547409929']]);
  });

  it('handles a mixed list of included and excluded funds', async () => {
    const provider = providerOf([
      fund({ fundId: 'in1' }),
      fund({ fundId: 'far', expiresAt: NOW + 30 * DAY }),
      fund({ fundId: 'gone', expiresAt: NOW - 1 }),
      fund({ fundId: 'forever', expiresAt: 0 }),
      fund({ fundId: 'in2', expiresAt: NOW + 6 * DAY }),
    ]);
    const result = await makeClient(provider).checkExpiringFunds([
      'in1',
      'far',
      'missing',
      'gone',
      'forever',
      'in2',
    ]);
    expect(result.map((n) => n.fundId)).toEqual(['in1', 'in2']);
  });
});

describe('checkExpiringFunds: already handled funds', () => {
  it('skips a fund that was already notified inside the current window', async () => {
    const store = new InMemoryNotificationStore();
    await store.append(sentLog('a', NOW - DAY));
    const provider = providerOf([fund({ fundId: 'a' })]);
    expect(await makeClient(provider, store).checkExpiringFunds(['a'])).toEqual([]);
  });

  it('treats an acknowledged notification as handled', async () => {
    const store = new InMemoryNotificationStore();
    await store.append(sentLog('a', NOW - DAY, 'acknowledged'));
    expect(await makeClient(providerOf([fund({ fundId: 'a' })]), store).checkExpiringFunds(['a'])).toEqual([]);
  });

  it('does not treat failed or bounced deliveries as handled', async () => {
    const store = new InMemoryNotificationStore();
    await store.append(sentLog('a', NOW - DAY, 'failed'));
    await store.append(sentLog('a', NOW - DAY, 'bounced'));
    expect(await makeClient(providerOf([fund({ fundId: 'a' })]), store).checkExpiringFunds(['a'])).toHaveLength(1);
  });

  it('ignores notifications sent before the current window (e.g. before an extension)', async () => {
    const store = new InMemoryNotificationStore();
    const expiresAt = NOW + 3 * DAY;
    await store.append(sentLog('a', expiresAt - THRESHOLD_DAYS * DAY - 1));
    expect(
      await makeClient(providerOf([fund({ fundId: 'a', expiresAt })]), store).checkExpiringFunds(['a'])
    ).toHaveLength(1);
  });

  it('end to end: a fund is not returned again after sendExpiryNotifications', async () => {
    const client = makeClient(providerOf([fund({ fundId: 'a' })]));
    const first = await client.checkExpiringFunds(['a']);
    await client.sendExpiryNotifications(first, ['email']);
    expect(await client.checkExpiringFunds(['a'])).toEqual([]);
  });
});

describe('checkExpiringFunds: errors are surfaced', () => {
  it('rejects when the provider fails, naming the fund, instead of returning []', async () => {
    const provider: FundExpiryDataProvider = {
      getFund: jest.fn(async (id: string) => {
        if (id === 'bad') throw new Error('RPC timeout');
        return fund({ fundId: id });
      }),
    };
    await expect(makeClient(provider).checkExpiringFunds(['a', 'bad'])).rejects.toThrow(
      'Failed to check expiring funds: fund bad: RPC timeout'
    );
  });

  it('rejects when the notification store cannot be read', async () => {
    const store: NotificationStore = {
      append: jest.fn(),
      getByFund: jest.fn(async () => {
        throw new Error('db down');
      }),
    };
    await expect(makeClient(providerOf([fund({ fundId: 'a' })]), store).checkExpiringFunds(['a'])).rejects.toThrow(
      'db down'
    );
  });

  it('rejects on malformed amounts from the provider', async () => {
    const provider = providerOf([fund({ fundId: 'a', totalAmount: 'lots' })]);
    await expect(makeClient(provider).checkExpiringFunds(['a'])).rejects.toThrow();
  });
});

describe('ContractFundExpiryDataProvider', () => {
  const contractFund = {
    id: 'a',
    name: 'Flood relief',
    total_amount: 5000n,
    released_amount: 1200n,
    expires_at: BigInt(NOW + 2 * DAY),
    is_active: true,
    current_status: 'active',
  };

  function provider(server: any) {
    return new ContractFundExpiryDataProvider('CCONTRACTID', server, 'Test SDF Network ; September 2015', 'GSOURCE');
  }

  it('simulates get_fund and maps the contract fund', async () => {
    const server = { simulateTransaction: jest.fn(async () => ({ result: { retval: contractFund } })) };
    const record = await provider(server).getFund('a');

    expect(mockContractCall).toHaveBeenCalledWith('get_fund', 'a');
    expect(server.simulateTransaction).toHaveBeenCalledTimes(1);
    expect(record).toEqual({
      fundId: 'a',
      fundName: 'Flood relief',
      expiresAt: NOW + 2 * DAY,
      totalAmount: '5000',
      releasedAmount: '1200',
      isActive: true,
      status: 'active',
    });
  });

  it('returns null for Option::None (missing fund)', async () => {
    const server = { simulateTransaction: jest.fn(async () => ({ result: { retval: null } })) };
    expect(await provider(server).getFund('missing')).toBeNull();
  });

  it('throws on a simulation error instead of reporting the fund as missing', async () => {
    const server = { simulateTransaction: jest.fn(async () => ({ error: 'HostError: budget exceeded' })) };
    await expect(provider(server).getFund('a')).rejects.toThrow('budget exceeded');
  });

  it('throws when the simulation has no return value', async () => {
    const server = { simulateTransaction: jest.fn(async () => ({})) };
    await expect(provider(server).getFund('a')).rejects.toThrow('returned no value');
  });

  it('throws when the server cannot simulate', async () => {
    await expect(provider({}).getFund('a')).rejects.toThrow('simulateTransaction');
  });

  it('is the default data source of the client', async () => {
    const server = { simulateTransaction: jest.fn(async () => ({ result: { retval: contractFund } })) };
    const client = new FundExpiryNotificationsClient(
      'CCONTRACTID',
      Keypair.random(),
      server,
      { notificationThresholdDays: THRESHOLD_DAYS, enableAutoNotifications: true }
    );
    const result = await client.checkExpiringFunds(['a']);
    expect(result.map((n) => [n.fundId, n.availableAmount, n.daysUntilExpiry])).toEqual([['a', '3800', 2]]);
  });
});
