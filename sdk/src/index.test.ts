import { createDisasterReliefSDK, TESTNET_CONFIG, MAINNET_CONFIG } from './index';

describe('createDisasterReliefSDK', () => {
  it('fails fast on placeholder contract ids with an actionable message', () => {
    expect(() => createDisasterReliefSDK(TESTNET_CONFIG)).toThrow(/Invalid SDK contract ID/);
    expect(() => createDisasterReliefSDK(TESTNET_CONFIG)).toThrow(/Replace placeholder contract IDs/i);
    expect(() => createDisasterReliefSDK(MAINNET_CONFIG)).toThrow(/Replace placeholder contract IDs/i);
  });

  it('fails when contractIds are missing', () => {
    expect(() => createDisasterReliefSDK({})).toThrow(/contractIds/);
  });
});