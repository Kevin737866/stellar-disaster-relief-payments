// Export all clients
export { AidClient, MAX_BATCH_SIZE, MIN_BATCH_SIZE } from './aidClient';
export { CostEstimationClient } from './costEstimation';
export type { CostEstimate, CostEstimationOptions, ContractInteractionType } from './costEstimation';
export { estimateContractCost, estimateMultipleContractCosts, estimateTotalCost } from './costEstimation';
export {
  BeneficiaryClient,
  DEFAULT_BENEFICIARY_PAGE_SIZE,
  MAX_BENEFICIARY_PAGE_SIZE,
} from './beneficiaryClient';
export {
  normalizePurpose,
  categorizePurpose,
  classifyPurpose,
  validatePurpose,
  isDisbursementPurposeCategory,
} from './purposeTaxonomy';
export { BeneficiaryIdentityClient } from './beneficiaryIdentity';
export {
  OfflineAuthClient,
  InMemorySMSChallengeStateStore,
  MAX_PAPER_BACKUP_CODES,
} from './offlineAuth';
export type {
  ConsumedSMSChallengeRecord,
  IssuedSMSChallengeRecord,
  OfflineAuthConfig,
  SMSChallengeStateSnapshot,
  SMSChallengeStateStore,
  SMSChallengeValidationReason,
  SMSChallengeValidationResult,
} from './offlineAuth';
export {
  MerchantClient,
  DEFAULT_MERCHANT_PAGE_SIZE,
  MAX_MERCHANT_PAGE_SIZE,
} from './merchantClient';
export { TransferClient } from './transferClient';
export { TrackerClient } from './trackerClient';
export { ReadCache } from './readCache';

import { StrKey } from 'stellar-sdk';
import { AidClient } from './aidClient';
import { FeeBumpClient } from './feeBumpClient';
import { TransactionSimulator } from './transactionSimulator';
import { logger } from './logger';
import { BeneficiaryClient } from './beneficiaryClient';
import { MerchantClient } from './merchantClient';
import { TransferClient } from './transferClient';
import { TrackerClient } from './trackerClient';

// Export Emergency Funds SDK
export { EmergencyFundsClient } from './emergencyFunds';
export { DonorTransparencyClient } from './donorTransparency';
export type { TaxDeductionPolicy, TaxReceipt } from './donorTransparency';
export type { ProofOfImpact, TrustedVerifier, ProofVerificationResult, TransparencyEntry } from './donorTransparency';
export { VALID_TRANSACTION_TYPES } from './donorTransparency';
export { FundExpiryNotificationsClient } from './fundExpiryNotifications';
export type {
  FundExpiryNotificationIdSource,
  RegisterFundExpiryNotificationResult,
} from './fundExpiryNotifications';
export { DuplicatePreventionClient } from './duplicatePrevention';

// Export Merchant Network SDK
export {
  MerchantNetworkSDK,
  CATEGORY_FOOD,
  CATEGORY_WATER,
  CATEGORY_SHELTER,
  CATEGORY_MEDICAL,
  CATEGORY_CLOTHING,
  CATEGORY_FUEL,
  STATUS_PENDING,
  STATUS_TRIAL,
  STATUS_ACTIVE,
  STATUS_SUSPENDED,
  STATUS_GRADUATED,
  PAYMENT_QR,
  PAYMENT_USSD,
  PAYMENT_NFC,
  PAYMENT_OFFLINE,
  PAYMENT_ONLINE,
} from './merchantNetwork';
export { MerchantApp } from './merchantApp';

// Export i18n (Internationalization) Support
export { I18nManager, defaultI18n, ERROR_MESSAGES } from './i18n';
export type { Language, ErrorMessage, LocalizedErrorMessages } from './i18n';

// Export all types
export * from './types';

// Export error types
export * from './errors';

// Export network configurations
// Note: RPC/Horizon URLs and network passphrases below are real network endpoints.
// The contractIds values are PLACEHOLDERS and must be replaced with live deployed contract
// addresses (e.g. starting with 'C...') produced by `soroban contract deploy`.
export const TESTNET_CONFIG = {
  network: 'testnet' as const,
  rpcUrl: 'https://soroban-testnet.stellar.org',
  horizonUrl: 'https://horizon-testnet.stellar.org',
  networkPassphrase: 'Test SDF Network ; September 2015',
  explorerUrl: 'https://stellar.expert/explorer/testnet',
  contractIds: {
    // [PLACEHOLDER] Replace with deployed contract ID (e.g. 'CA...')
    platform: '<PLACEHOLDER_PLATFORM_CONTRACT_ID>',
    aidRegistry: '<PLACEHOLDER_AID_REGISTRY_CONTRACT_ID>',
    beneficiaryManager: '<PLACEHOLDER_BENEFICIARY_MANAGER_CONTRACT_ID>',
    merchantNetwork: '<PLACEHOLDER_MERCHANT_NETWORK_CONTRACT_ID>',
    cashTransfer: '<PLACEHOLDER_CASH_TRANSFER_CONTRACT_ID>',
    supplyChainTracker: '<PLACEHOLDER_SUPPLY_CHAIN_TRACKER_CONTRACT_ID>',
    antiFraud: '<PLACEHOLDER_ANTI_FRAUD_CONTRACT_ID>'
  }
};

export const MAINNET_CONFIG = {
  network: 'mainnet' as const,
  rpcUrl: 'https://soroban.stellar.org',
  horizonUrl: 'https://horizon.stellar.org',
  networkPassphrase: 'Public Global Stellar Network ; September 2015',
  explorerUrl: 'https://stellar.expert/explorer/public',
  contractIds: {
    // [PLACEHOLDER] Replace with deployed mainnet contract ID (e.g. 'CA...')
    platform: '<PLACEHOLDER_MAINNET_PLATFORM_CONTRACT_ID>',
    aidRegistry: '<PLACEHOLDER_MAINNET_AID_REGISTRY_CONTRACT_ID>',
    beneficiaryManager: '<PLACEHOLDER_MAINNET_BENEFICIARY_MANAGER_CONTRACT_ID>',
    merchantNetwork: '<PLACEHOLDER_MAINNET_MERCHANT_NETWORK_CONTRACT_ID>',
    cashTransfer: '<PLACEHOLDER_MAINNET_CASH_TRANSFER_CONTRACT_ID>',
    supplyChainTracker: '<PLACEHOLDER_MAINNET_SUPPLY_CHAIN_TRACKER_CONTRACT_ID>',
    antiFraud: '<PLACEHOLDER_MAINNET_ANTI_FRAUD_CONTRACT_ID>'
  }
};

const REQUIRED_CONTRACT_KEYS = [
  'platform',
  'aidRegistry',
  'beneficiaryManager',
  'merchantNetwork',
  'cashTransfer',
  'supplyChainTracker',
  'antiFraud',
] as const;

export function isPlaceholderContractId(contractId: unknown): boolean {
  if (typeof contractId !== 'string') return true;
  const trimmed = contractId.trim();
  return (
    trimmed.length === 0 ||
    trimmed === 'CONTRACT_ID_HERE' ||
    trimmed.includes('PLACEHOLDER') ||
    trimmed.startsWith('<')
  );
}

/**
 * Validate `NetworkConfig` at SDK initialization so placeholder or malformed
 * contract IDs fail immediately with actionable setup instructions (#161).
 */
export function assertValidNetworkConfig(config: any): void {
  if (!config || typeof config !== 'object' || !config.contractIds || typeof config.contractIds !== 'object') {
    throw new Error(
      'Invalid SDK NetworkConfig: provide `contractIds` containing deployed Soroban contract addresses (`C...`).'
    );
  }
  for (const key of REQUIRED_CONTRACT_KEYS) {
    const id = config.contractIds[key];
    if (isPlaceholderContractId(id)) {
      throw new Error(
        `SDK initialization failed: contractIds.${key} is still a placeholder ("${String(id)}"). ` +
          'Deploy the contracts (`soroban contract deploy`) and pass deployed `C...` contract IDs instead of TESTNET_CONFIG/MAINNET_CONFIG templates.'
      );
    }
    if (!StrKey.isValidContract(id)) {
      throw new Error(
        `SDK initialization failed: contractIds.${key} ("${id}") is not a valid Soroban contract address (expected 56-char C... StrKey).`
      );
    }
  }
}

// Export utility functions
export const createDisasterReliefSDK = (config: any) => {
  assertValidNetworkConfig(config);
  if (config.logging) {
    logger.configure(config.logging);
  }
  return {
    aidClient: new AidClient(config),
    beneficiaryClient: new BeneficiaryClient(config),
    merchantClient: new MerchantClient(config),
    transferClient: new TransferClient(config),
    trackerClient: new TrackerClient(config),
    feeBumpClient: new FeeBumpClient(config),
    transactionSimulator: new TransactionSimulator(config),
  };
};

// Export constants
export const DISASTER_TYPES = {
  EARTHQUAKE: 'earthquake',
  FLOOD: 'flood',
  HURRICANE: 'hurricane',
  WILDFIRE: 'wildfire',
  DROUGHT: 'drought',
  PANDEMIC: 'pandemic',
  CONFLICT: 'conflict',
  TSUNAMI: 'tsunami'
} as const;

export const SUPPLY_TYPES = {
  FOOD: 'food',
  WATER: 'water',
  MEDICINE: 'medicine',
  SHELTER: 'shelter',
  CLOTHING: 'clothing',
  HYGIENE: 'hygiene',
  TOOLS: 'tools',
  FUEL: 'fuel'
} as const;

export const BUSINESS_TYPES = {
  GROCERY: 'grocery',
  PHARMACY: 'pharmacy',
  HARDWARE: 'hardware',
  FUEL_STATION: 'fuel_station',
  CLOTHING: 'clothing',
  RESTAURANT: 'restaurant',
  TRANSPORT: 'transport',
  COMMUNICATION: 'communication'
} as const;
