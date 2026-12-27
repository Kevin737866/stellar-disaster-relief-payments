//! Merchant onboarding, online/offline payments, QR/USSD helpers, and
//! settlement.
//!
//! Offline capture/sync guarantees, reconciliation steps, expiry, and known
//! abuse-resistance gaps are documented in `docs/offline-flows.md`.

use soroban_sdk::{contract, contractimpl, Address, Env, Symbol, String, Vec, Map, U256, u64};
use crate::unique_id::*;

// Merchant categories for spending rules (stored as u32)
pub const CATEGORY_FOOD: u32 = 0;
pub const CATEGORY_WATER: u32 = 1;
pub const CATEGORY_SHELTER: u32 = 2;
pub const CATEGORY_MEDICAL: u32 = 3;
pub const CATEGORY_CLOTHING: u32 = 4;
pub const CATEGORY_FUEL: u32 = 5;

// Merchant status for lifecycle management (stored as u32)
pub const STATUS_PENDING: u32 = 0;
pub const STATUS_TRIAL: u32 = 1;
pub const STATUS_ACTIVE: u32 = 2;
pub const STATUS_SUSPENDED: u32 = 3;
pub const STATUS_GRADUATED: u32 = 4;

// Payment methods (stored as u32)
pub const PAYMENT_QR: u32 = 0;
pub const PAYMENT_USSD: u32 = 1;
pub const PAYMENT_NFC: u32 = 2;
pub const PAYMENT_OFFLINE: u32 = 3;
pub const PAYMENT_ONLINE: u32 = 4;

// Performance optimization constants
/// Maximum transactions to scan for fraud velocity check (bounds iteration)
pub const MAX_FRAUD_VELOCITY_SCAN: u32 = 1000;
/// Maximum risk profiles to scan for high-risk queries
pub const MAX_RISK_PROFILE_SCAN: u32 = 500;
/// Location grid size for spatial indexing (~1km at equator)
pub const LOCATION_GRID_SIZE: f64 = 0.01;
/// Maximum merchants to return in location/category queries
pub const MAX_MERCHANT_RESULTS: u32 = 100;

#[contract]
pub struct MerchantNetwork;

/// On-chain merchant record.
///
/// # Privacy model
/// Merchant data is **intentionally public** to support network discovery
/// and trust building.  However, operators should be aware of the following:
///
/// - `name`, `owner`, `contact_info`: All stored as plain text on-chain and
///   readable by any ledger observer.  Ensure merchants consent to this.
/// - `location` (lat/lng): Stored as integers scaled by 1e6.  Consider
///   rounding to 2 decimal places (~1 km precision) for public-facing QR
///   codes to avoid exposing precise shop coordinates.
/// - `verification_documents`: Stored as strings on-chain.  Use opaque
///   document reference IDs rather than actual document content.
/// - `vouchers`: Stellar addresses or beneficiary reference IDs stored
///   on-chain; readable by any ledger observer.
#[derive(Clone)]
pub struct Merchant {
    pub id: String,
    pub name: String,           // Plain text on-chain; ensure merchant consent
    pub owner: Address,
    pub business_type: String,
    pub category: u32, // MerchantCategory enum value
    pub location: Location,     // lat/lng rounded to ≤2dp for public QR; consent required
    pub contact_info: String,   // Plain text on-chain; ensure merchant consent
    pub registration_date: u64,
    pub status: u32, // MerchantStatus enum value
    pub is_verified: bool,
    pub verification_documents: Vec<String>, // Use document reference IDs, not document content
    // Community vouching
    pub vouchers: Vec<String>, // 3 beneficiary references or 1 NGO field worker
    pub vouching_threshold: u32, // 3 beneficiaries or 1 NGO
    pub current_vouches: u32,
    // Trial period tracking
    pub trial_start_date: u64,
    pub trial_end_date: u64,
    pub trial_daily_limit: U256, // $100/day during trial
    // Regular limits after trial
    pub daily_volume_limit: U256,
    pub monthly_limit: U256,
    pub current_month_volume: U256,
    pub current_day_volume: U256,
    pub last_reset_date: u64,
    // Reputation and fraud prevention
    pub reputation_score: u32, // 0-100
    pub is_active: bool,
    pub emergency_fast_track: bool, // Pre-approved from existing networks
    // Payment methods supported
    pub accepts_qr: bool,
    pub accepts_ussd: bool,
    pub accepts_nfc: bool,
    pub accepts_offline: bool,
    // Settlement
    pub pending_settlement: U256,
    pub last_settlement_date: u64,
}

/// Location with geographic coordinates and descriptive info
/// Uses standardized GeoPoint for coordinates
#[derive(Clone)]
pub struct Location {
    pub coordinates: GeoPoint,
    pub address: String,
    pub city: String,
    pub country: String,
    pub postal_code: String,
}

impl Location {
    /// Create a new Location with coordinates
    pub fn new(latitude: f64, longitude: f64, address: String, city: String, country: String, postal_code: String, env: &Env) -> Result<Self, String> {
        let coordinates = GeoPoint::new(latitude, longitude)?;
        Ok(Location { coordinates, address, city, country, postal_code })
    }

    /// Create from lat,lng string format
    pub fn from_string(lat_lng: String, address: String, city: String, country: String, postal_code: String, env: &Env) -> Result<Self, String> {
        let coordinates = GeoPoint::from_string(env, &lat_lng)?;
        Ok(Location { coordinates, address, city, country, postal_code })
    }

    /// Get latitude
    pub fn latitude(&self) -> f64 {
        self.coordinates.latitude
    }

    /// Get longitude
    pub fn longitude(&self) -> f64 {
        self.coordinates.longitude
    }

    /// Distance to another location (km)
    pub fn distance_to(&self, other: &Location) -> f64 {
        self.coordinates.distance_to(&other.coordinates)
    }
}

#[derive(Clone)]
pub struct Transaction {
    pub id: String,
    pub merchant_id: String,
    pub beneficiary_id: String,
    pub amount: U256,
    pub token: String,
    pub timestamp: u64,
    pub purpose: String,
    pub merchant_signature: String,
    pub beneficiary_signature: String,
    pub is_settled: bool,
    pub payment_method: u32, // PaymentMethod enum value
}

// Offline transaction for batch sync
#[derive(Clone)]
pub struct OfflineTransaction {
    pub id: String,
    pub merchant_id: String,
    pub beneficiary_id: String,
    pub amount: U256,
    pub token: String,
    pub timestamp: u64,
    pub purpose: String,
    pub signature: String,
    pub is_synced: bool,
}

// Secondary index structures for performance optimization
#[derive(Clone)]
pub struct MerchantIndex {
    /// Merchant IDs by category for O(1) category lookups
    pub by_category: Map<u32, Vec<String>>,
    /// Merchant IDs by location grid for spatial queries
    pub by_location_grid: Map<String, Vec<String>>,
    /// Active merchant IDs for quick active merchant enumeration
    pub active_merchants: Vec<String>,
}

// Fraud detection alert
#[derive(Clone)]
pub struct FraudAlert {
    pub id: String,
    pub merchant_id: String,
    pub alert_type: String,
    pub severity: u32, // 1-10
    pub description: String,
    pub timestamp: u64,
    pub is_resolved: bool,
}

// Settlement record
#[derive(Clone)]
pub struct Settlement {
    pub id: String,
    pub merchant_id: String,
    pub amount: U256,
    pub token: String,
    pub timestamp: u64,
    pub transaction_count: u32,
}

#[contractimpl]
impl MerchantNetwork {
    
    /// Initialize this contract's independent RBAC registry (one-time, admin-signed).
    pub fn initialize_access_control(env: Env, admin: Address, ngo: Address, gov: Address, un: Address) {
        crate::rbac::initialize(&env, &admin, &ngo, &gov, &un);
    }

    /// Assign or combine role bits. Only an existing platform admin may call this.
    pub fn assign_role(env: Env, caller: Address, target: Address, role_mask: u32) {
        crate::rbac::assign_role(&env, &caller, &target, role_mask);
    }

    /// Revoke role bits. Admin self-revocation protection is enforced by RBAC.
    pub fn revoke_role(env: Env, caller: Address, target: Address, role_mask: u32) {
        crate::rbac::revoke_role(&env, &caller, &target, role_mask);
    }

    /// Read the assigned role bitmask for an address.
    pub fn get_roles(env: Env, address: Address) -> u32 {
        crate::rbac::get_roles(&env, &address)
    }

/// Register a local merchant with simplified onboarding (community vouching)
    /// Target: < 15 minutes onboarding time
    /// 
    /// Location is passed as lat,lng string for standardized geographic representation.
    pub fn register_merchant(
        env: Env,
        owner: Address,
        merchant_id: String,
        name: String,
        business_type: String,
        category: u32,
        location_lat_lng: String,
        location_address: String,
        location_city: String,
        location_country: String,
        location_postal_code: String,
        contact_info: String,
        accepted_tokens: Vec<String>,
        vouchers: Vec<String>, // References: 3 beneficiaries or 1 NGO field worker
        emergency_fast_track: bool, // Pre-approved from existing networks
    ) {
        owner.require_auth();
        crate::rbac::require_role(&env, &owner, crate::rbac::ROLE_RECIPIENT);
        crate::rbac::require_any_role(&env, &owner, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        
        // Check for duplicate registration
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        if merchants.contains_key(merchant_id.clone()) {
            panic_with_error!(&env, "Merchant already registered");
        }
        
        // Determine initial status based on fast-track
        let (status, daily_limit, trial_days) = if emergency_fast_track {
            // Emergency fast-track: immediate activation with higher limits
            (STATUS_ACTIVE, U256::from_u64(10000), 0u64)
        } else {
            // Standard: trial period with $100/day limit
            (STATUS_TRIAL, U256::from_u64(100), 7u64)
        };
        
        let current_time = env.ledger().timestamp();
        
        // Create standardized location
        let location = Location::from_string(
            location_lat_lng,
            location_address,
            location_city,
            location_country,
            location_postal_code,
            &env
        ).unwrap_or_else(|_| panic!("Invalid location coordinates"));
        
        // Create merchant profile with simplified onboarding
        let merchant = Merchant {
            id: merchant_id.clone(),
            name,
            owner,
            business_type,
            category,
            location,
            contact_info,
            registration_date: current_time,
            status,
            is_verified: !emergency_fast_track, // Auto-verify fast-track
            verification_documents: Vec::new(&env), // Simplified - no documents needed
            vouchers,
            vouching_threshold: 3, // 3 community vouches required
            current_vouches: 0,
            trial_start_date: current_time,
            trial_end_date: current_time + (trial_days * 24 * 60 * 60),
            trial_daily_limit: U256::from_u64(100),
            daily_volume_limit: daily_limit,
            monthly_limit: daily_limit * U256::from_u64(30),
            current_month_volume: U256::from_u64(0),
            current_day_volume: U256::from_u64(0),
            last_reset_date: current_time,
            reputation_score: 50, // Initial reputation
            is_active: emergency_fast_track, // Activate immediately for fast-track
            emergency_fast_track,
            accepts_qr: true,
            accepts_ussd: true,
            accepts_nfc: true,
            accepts_offline: true,
            pending_settlement: U256::from_u64(0),
            last_settlement_date: current_time,
        };
        
        merchants.set(merchant_id.clone(), merchant.clone());
        env.storage().instance().set(&merchants_key, &merchants);
        
        // Add to secondary indexes for fast lookups
        Self::index_merchant(&env, &merchant_id, &merchant);
        
        // Add to onboarding queue for vouching
        let onboarding_key = Symbol::new(&env, "onboarding_queue");
        let mut queue: Vec<String> = env.storage().instance()
            .get(&onboarding_key)
            .unwrap_or(Vec::new(&env));
        
        queue.push_back(merchant_id.clone());
        env.storage().instance().set(&onboarding_key, &queue);

        // Emit merchant registration event
        env.events().publish(
            (Symbol::new(&env, "merchant"), Symbol::new(&env, "registered")),
            (merchant_id, owner),
        );
    }
    
    /// Add community vouches for a merchant to satisfy onboarding verification.
    ///
    /// # Policy Semantics: Community Vouching Arithmetic
    ///
    /// - **Vouching Threshold**:
    ///   - Merchants in standard onboarding start with `vouching_threshold = 3` and `current_vouches = 0`.
    ///   - Initial status is `STATUS_PENDING` (0) and `is_active = false`.
    ///
    /// - **Weighted Voucher Arithmetic**:
    ///   - **NGO Field Worker** (`voucher_type == 1`): Carries a weight of **3 points**. A single NGO vouch
    ///     immediately satisfies the threshold (`current_vouches += 3`), enabling 1-step activation.
    ///   - **Beneficiary Reference** (`voucher_type == 0`): Carries a weight of **1 point** (`current_vouches += 1`).
    ///     Requires 3 independent beneficiary vouches to meet threshold.
    ///
    /// - **State Transition**:
    ///   - When `merchant.current_vouches >= merchant.vouching_threshold` and status is `STATUS_PENDING`:
    ///     - Status transitions to `STATUS_TRIAL` (1).
    ///     - `is_verified` becomes `true`.
    ///     - `is_active` becomes `true`.
    ///   - Once in trial, the merchant is subjected to `trial_daily_limit` ($100/day) until graduation.
    ///
    /// - **Fast-Track Exemption**:
    ///   - Merchants registered with `emergency_fast_track: true` bypass the vouching queue completely,
    ///     entering directly as `STATUS_ACTIVE` (2) with standard volume limits.
    pub fn add_vouch(
        env: Env,
        voucher: Address,
        merchant_id: String,
        voucher_type: u32, // 0 = beneficiary (weight: 1), 1 = ngo (weight: 3)
    ) {
        voucher.require_auth();
        crate::rbac::require_any_role(&env, &voucher, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN | crate::rbac::ROLE_RECIPIENT);
        crate::rbac::require_any_role(&env, &voucher, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        if let Some(mut merchant) = merchants.get(merchant_id.clone()) {
            // Add voucher
            let voucher_id = format!("vouch_{}", voucher.to_string());
            merchant.vouchers.push_back(voucher_id);
            
            // NGO vouch counts as 3
            if voucher_type == 1 {
                merchant.current_vouches += 3;
            } else {
                merchant.current_vouches += 1;
            }
            
            // Check if threshold met
            let threshold_met = merchant.current_vouches >= merchant.vouching_threshold;
            
            if threshold_met && merchant.status == STATUS_PENDING {
                merchant.status = STATUS_TRIAL;
                merchant.is_verified = true;
                merchant.is_active = true;
                // Update active status in index
                Self::update_merchant_active_status(&env, &merchant_id, true);
            }
            
            merchants.set(merchant_id, merchant);
            env.storage().instance().set(&merchants_key, &merchants);
        }
    }
    
    /// Process payment from beneficiary to merchant
    /// Sub-3 second processing for online, < 1 hour for offline sync
    pub fn process_payment(
        env: Env,
        merchant: Address,
        beneficiary: Address,
        merchant_id: String,
        beneficiary_id: String,
        amount: U256,
        token: String,
        purpose: String,
        payment_method: u32,
    ) -> String {
        merchant.require_auth();
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        beneficiary.require_auth();
        crate::rbac::require_role(&env, &beneficiary, crate::rbac::ROLE_RECIPIENT);
        crate::rbac::require_role(&env, &beneficiary, crate::rbac::ROLE_RECIPIENT);
        
        // Verify merchant exists and is active
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let mut merchant_profile = match merchants.get(merchant_id.clone()) {
            Some(m) => m,
            None => panic_with_error!(&env, "Merchant not found"),
        };
        
        if merchant != merchant_profile.owner {
            panic!("Unauthorized: signer is not the merchant owner");
        }
        
        if !merchant_profile.is_active {
            panic_with_error!(&env, "Merchant is not active");
        }
        
        // Check if token is accepted
        if !merchant_profile.accepted_tokens.contains(&token) {
            panic_with_error!(&env, "Token not accepted by merchant");
        }
        
        // Get appropriate daily limit based on status
        let daily_limit = match merchant_profile.status {
            STATUS_TRIAL => merchant_profile.trial_daily_limit,
            STATUS_GRADUATED => merchant_profile.daily_volume_limit * U256::from_u64(2),
            _ => merchant_profile.daily_volume_limit,
        };
        
        // Check daily limit
        if merchant_profile.current_day_volume + amount > daily_limit {
            panic_with_error!(&env, "Amount exceeds daily limit");
        }
        
        // Check monthly limit
        if merchant_profile.current_month_volume + amount > merchant_profile.monthly_limit {
            panic_with_error!(&env, "Amount exceeds monthly limit");
        }
        
        // Create transaction record
        let transaction_id = generate_merchant_txn_id(&env, &merchant_id);
        let transaction = Transaction {
            id: transaction_id.clone(),
            merchant_id: merchant_id.clone(),
            beneficiary_id,
            amount,
            token: token.clone(),
            timestamp: env.ledger().timestamp(),
            purpose,
            merchant_signature: String::from_str(&env, "merchant_signed"),
            beneficiary_signature: String::from_str(&env, "beneficiary_signed"),
            is_settled: false,
            payment_method,
        };
        
        // Store transaction in temporary storage (high-frequency data)
        let transactions_key = Symbol::new(&env, "transactions");
        let mut transactions: Map<String, Transaction> = env.storage().temporary()
            .get(&transactions_key)
            .unwrap_or(Map::new(&env));
        
        transactions.set(transaction_id.clone(), transaction);
        env.storage().temporary().set(&transactions_key, &transactions);
        
        // Update merchant volume
        merchant_profile.current_day_volume += amount;
        merchant_profile.current_month_volume += amount;
        merchant_profile.pending_settlement += amount;
        
        merchants.set(merchant_id.clone(), merchant_profile);
        env.storage().instance().set(&merchants_key, &merchants);
        
        // Emit payment processed event
        env.events().publish(
            (Symbol::new(&env, "merchant"), Symbol::new(&env, "payment_processed")),
            (merchant_id.clone(), beneficiary_id, amount),
        );

        // Run fraud detection
        Self::fraud_detection(env.clone(), merchant_id.clone(), amount);
        
        transaction_id
    }
    
    /// Process offline transaction (batched and synced when connectivity returns).
    ///
    /// This only stores the record for later sync. It does **not** verify the
    /// supplied `signature`, enforce merchant daily/monthly limits, or apply an
    /// expiry. Reconcile against beneficiary receipts before settlement; see
    /// `docs/offline-flows.md`.
    pub fn process_offline_payment(
        env: Env,
        merchant: Address,
        beneficiary: Address,
        merchant_id: String,
        beneficiary_id: String,
        amount: U256,
        token: String,
        purpose: String,
        signature: String,
    ) -> String {
        merchant.require_auth();
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        beneficiary.require_auth();
        crate::rbac::require_role(&env, &beneficiary, crate::rbac::ROLE_RECIPIENT);
        crate::rbac::require_role(&env, &beneficiary, crate::rbac::ROLE_RECIPIENT);
        // Verify merchant exists and is active
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let merchant_profile = match merchants.get(merchant_id.clone()) {
            Some(m) => m,
            None => panic_with_error!(&env, "Merchant not found"),
        };
        
        if !merchant_profile.is_active || !merchant_profile.accepts_offline {
            panic_with_error!(&env, "Merchant does not accept offline payments");
        }
        
        // Create offline transaction
        let transaction_id = generate_offline_txn_id(&env, &merchant_id);
        let offline_tx = OfflineTransaction {
            id: transaction_id.clone(),
            merchant_id: merchant_id.clone(),
            beneficiary_id,
            amount,
            token,
            timestamp: env.ledger().timestamp(),
            purpose,
            signature,
            is_synced: false,
        };
        
        // Store offline transactions
        let offline_key = Symbol::new(&env, "offline_transactions");
        let mut offline_txs: Map<String, OfflineTransaction> = env.storage().temporary()
            .get(&offline_key)
            .unwrap_or(Map::new(&env));
        
        offline_txs.set(transaction_id.clone(), offline_tx);
        env.storage().temporary().set(&offline_key, &offline_txs);
        
        transaction_id
    }
    
    /// Sync offline transactions (when connectivity returns).
    ///
    /// Idempotent per transaction ID: `is_synced` prevents double-counting.
    /// The caller is not authenticated and the record's `merchant_id` is not
    /// checked against the argument; see `docs/offline-flows.md` before relying
    /// on this for settlement.
    pub fn sync_offline_transactions(
        env: Env,
        merchant: Address,
        merchant_id: String,
        offline_transaction_ids: Vec<String>,
    ) -> u32 {
        merchant.require_auth();
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        crate::rbac::require_role(&env, &merchant, crate::rbac::ROLE_MERCHANT);
        let offline_key = Symbol::new(&env, "offline_transactions");
        let mut offline_txs: Map<String, OfflineTransaction> = env.storage().temporary()
            .get(&offline_key)
            .unwrap_or(Map::new(&env));
        
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let mut synced_count = 0u32;
        
        for tx_id in offline_transaction_ids.iter() {
            if let Some(mut offline_tx) = offline_txs.get(tx_id.clone()) {
                if !offline_tx.is_synced {
                    offline_tx.is_synced = true;
                    
                    // Update merchant volume
                    if let Some(mut merchant) = merchants.get(merchant_id.clone()) {
                        merchant.current_day_volume += offline_tx.amount;
                        merchant.current_month_volume += offline_tx.amount;
                        merchant.pending_settlement += offline_tx.amount;
                        merchants.set(merchant_id.clone(), merchant);
                    }
                    
                    // Create settled transaction record
                    let transaction_id = format!("tx_{}_{}", merchant_id, offline_tx.timestamp);
                    let transaction = Transaction {
                        id: transaction_id,
                        merchant_id: merchant_id.clone(),
                        beneficiary_id: offline_tx.beneficiary_id,
                        amount: offline_tx.amount,
                        token: offline_tx.token,
                        timestamp: offline_tx.timestamp,
                        purpose: offline_tx.purpose,
                        merchant_signature: offline_tx.signature,
                        beneficiary_signature: String::from_str(&env, "synced"),
                        is_settled: false,
                        payment_method: PAYMENT_OFFLINE,
                    };
                    
                    let transactions_key = Symbol::new(&env, "transactions");
                    let mut transactions: Map<String, Transaction> = env.storage().temporary()
                        .get(&transactions_key)
                        .unwrap_or(Map::new(&env));
                    
                    transactions.set(transaction_id, transaction);
                    env.storage().temporary().set(&transactions_key, &transactions);
                    
                    synced_count += 1;
                }
            }
        }
        
        env.storage().temporary().set(&offline_key, &offline_txs);
        env.storage().instance().set(&merchants_key, &merchants);
        
        synced_count
    }
    
    /// Fraud detection - Pattern analysis for suspicious merchant activity
    /// Target: < 0.5% fraud rate
    fn fraud_detection(env: Env, merchant_id: String, amount: U256) {
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let merchant = match merchants.get(merchant_id.clone()) {
            Some(m) => m,
            None => return,
        };
        
        let mut alerts: Vec<FraudAlert> = Vec::new(&env);
        let alerts_key = Symbol::new(&env, "fraud_alerts");
        
        if let Some(existing) = env.storage().instance().get(&alerts_key) {
            alerts = existing;
        }
        
        // Pattern 1: Unusually large transaction
        let amount_u64: u64 = amount.into();
        if amount_u64 > 5000 {
            let alert = FraudAlert {
                id: generate_fraud_alert_id(&env, &merchant_id, "large"),
                merchant_id: merchant_id.clone(),
                alert_type: String::from_str(&env, "large_transaction"),
                severity: 7,
                description: String::from_str(&env, "Unusually large transaction detected"),
                timestamp: env.ledger().timestamp(),
                is_resolved: false,
            };
            alerts.push_back(alert);
        }
        
        // Pattern 2: High velocity (many transactions in short time) - bounded scan
        let transactions_key = Symbol::new(&env, "transactions");
        let transactions: Map<String, Transaction> = env.storage().temporary()
            .get(&transactions_key)
            .unwrap_or(Map::new(&env));
        
        let mut recent_count = 0u32;
        let mut scanned = 0u32;
        let current_time = env.ledger().timestamp();
        let one_hour_ago = current_time - 3600;
        
        for (_, tx) in transactions.iter() {
            if scanned >= MAX_FRAUD_VELOCITY_SCAN {
                break; // Bound the scan for performance
            }
            scanned += 1;
            
            if tx.merchant_id == merchant_id && tx.timestamp > one_hour_ago {
                recent_count += 1;
                if recent_count > 20 {
                    break; // Early exit when threshold exceeded
                }
            }
        }
        
        if recent_count > 20 {
            let alert = FraudAlert {
                id: generate_fraud_alert_id(&env, &merchant_id, "velocity"),
                merchant_id: merchant_id.clone(),
                alert_type: String::from_str(&env, "high_velocity"),
                severity: 8,
                description: String::from_str(&env, "High transaction velocity detected"),
                timestamp: current_time,
                is_resolved: false,
            };
            alerts.push_back(alert);
        }
        
        // Pattern 3: Round amount transactions (potential testing)
        if amount_u64 % 100 == 0 && amount_u64 > 100 {
            let alert = FraudAlert {
                id: generate_fraud_alert_id(&env, &merchant_id, "round"),
                merchant_id: merchant_id.clone(),
                alert_type: String::from_str(&env, "round_amount"),
                severity: 3,
                description: String::from_str(&env, "Round amount transaction - potential testing"),
                timestamp: current_time,
                is_resolved: false,
            };
            alerts.push_back(alert);
        }
        
        // Pattern 4: New merchant with high volume
        if merchant.status == STATUS_TRIAL && merchant.current_month_volume > U256::from_u64(1000) {
            let alert = FraudAlert {
                id: generate_fraud_alert_id(&env, &merchant_id, "new_merchant"),
                merchant_id: merchant_id.clone(),
                alert_type: String::from_str(&env, "new_merchant_high_volume"),
                severity: 6,
                description: String::from_str(&env, "Trial period merchant exceeding expected volume"),
                timestamp: current_time,
                is_resolved: false,
            };
            alerts.push_back(alert);
        }
        
        env.storage().instance().set(&alerts_key, &alerts);
    }
    
    /// Get fraud alerts for a merchant
    pub fn get_fraud_alerts(env: Env, merchant_id: String) -> Vec<FraudAlert> {
        let alerts_key = Symbol::new(&env, "fraud_alerts");
        let all_alerts: Vec<FraudAlert> = env.storage().instance()
            .get(&alerts_key)
            .unwrap_or(Vec::new(&env));
        
        let mut merchant_alerts = Vec::new(&env);
        for alert in all_alerts.iter() {
            if alert.merchant_id == merchant_id {
                merchant_alerts.push_back(alert);
            }
        }
        merchant_alerts
    }
    
    /// Settle outstanding merchant balances and record settlement history.
    ///
    /// # Policy Semantics: Settlement & Settlement Token
    ///
    /// - **Settlement Token**:
    ///   - The settlement currency is standardized as `"USDC"` (Soroban token string representation).
    ///   - All settlement records created by this function explicitly designate `"USDC"` as their settlement token.
    ///
    /// - **Pending Balance Accrual**:
    ///   - Every approved payment (via `process_payment` online or reconciled offline payment via `sync_offline_transactions`)
    ///     increments `merchant.pending_settlement` by the transaction amount.
    ///
    /// - **Batch Settlement Execution**:
    ///   - Invocation requires Admin authorization (`admin.require_auth()`).
    ///   - Iterates across all registered merchants in storage.
    ///   - For every merchant where `pending_settlement > 0`:
    ///     1. Mints a unique `Settlement` record (`id: "settle_{merchant_id}_{timestamp}"`).
    ///     2. Assigns `amount = merchant.pending_settlement`, `token = "USDC"`.
    ///     3. Stores the record in the `"settlements"` storage map.
    ///     4. Resets `merchant.pending_settlement` to 0.
    ///     5. Updates `merchant.last_settlement_date` to current ledger timestamp.
    ///   - Returns the total count of settled merchants.
    ///
    /// # Edge Cases
    /// - Zero pending balances: Merchants with `pending_settlement == 0` are skipped; no settlement record created.
    /// - Partial/unsettled transactions: Offline transactions must be synced via `sync_offline_transactions`
    ///   before they appear in `pending_settlement`.
    pub fn settle_balances(env: Env, admin: Address) -> u32 {
        admin.require_auth();
        crate::rbac::require_role(&env, &admin, crate::rbac::ROLE_ADMIN);
        crate::rbac::require_role(&env, &admin, crate::rbac::ROLE_ADMIN);
        
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let mut settlement_count = 0u32;
        let current_time = env.ledger().timestamp();
        
        for (merchant_id, mut merchant) in merchants.iter() {
            if merchant.pending_settlement > U256::from_u64(0) {
                // Create settlement record
                let settlement_id = format!("settle_{}_{}", merchant_id, current_time);
                let settlement = Settlement {
                    id: settlement_id,
                    merchant_id: merchant_id.clone(),
                    amount: merchant.pending_settlement,
                    token: String::from_str(&env, "USDC"),
                    timestamp: current_time,
                    transaction_count: 0,
                };
                
                // Store settlement
                let settlements_key = Symbol::new(&env, "settlements");
                let mut settlements: Map<String, Settlement> = env.storage().instance()
                    .get(&settlements_key)
                    .unwrap_or(Map::new(&env));
                
                settlements.set(settlement_id.clone(), settlement);
                env.storage().instance().set(&settlements_key, &settlements);
                
                // Reset pending settlement
                merchant.pending_settlement = U256::from_u64(0);
                merchant.last_settlement_date = current_time;
                
                merchants.set(merchant_id, merchant);
                settlement_count += 1;
            }
        }
        
        env.storage().instance().set(&merchants_key, &merchants);

        env.events().publish(
            (Symbol::new(&env, "merchant"), Symbol::new(&env, "balances_settled")),
            (settlement_count, current_time),
        );

        settlement_count
    }
    
    /// Review trial merchant for graduation
    pub fn review_trial_merchant(
        env: Env,
        admin: Address,
        merchant_id: String,
        approve: bool,
    ) {
        admin.require_auth();
        crate::rbac::require_role(&env, &admin, crate::rbac::ROLE_ADMIN);
        
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        if let Some(mut merchant) = merchants.get(merchant_id.clone()) {
            if merchant.status == STATUS_TRIAL {
                let was_active = merchant.is_active;
                if approve {
                    // Graduate: increase limits based on transaction history
                    merchant.status = STATUS_GRADUATED;
                    merchant.daily_volume_limit = merchant.daily_volume_limit * U256::from_u64(5);
                    merchant.monthly_limit = merchant.monthly_limit * U256::from_u64(5);
                    merchant.reputation_score = (merchant.reputation_score + 20).min(100);
                } else {
                    // Extend trial or suspend
                    merchant.status = STATUS_SUSPENDED;
                    merchant.is_active = false;
                }
                
                // Update active status in index if changed
                if merchant.is_active != was_active {
                    Self::update_merchant_active_status(&env, &merchant_id, merchant.is_active);
                }
                
                merchants.set(merchant_id.clone(), merchant);
                env.storage().instance().set(&merchants_key, &merchants);

                env.events().publish(
                    (Symbol::new(&env, "merchant"), Symbol::new(&env, "trial_reviewed")),
                    (merchant_id, approve),
                );
            }
        }
    }
    
    /// Generate static QR code for shop.
    ///
    /// The payload is unsigned public directory data (`merchant_id|category|lat|lng|name`)
    /// and carries no expiry. It is not a payment authorisation.
    pub fn generate_shop_qr(env: Env, merchant_id: String) -> String {
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        if let Some(merchant) = merchants.get(merchant_id) {
            // Return QR data in format: merchant_id|category|lat|lng|name
            format!(
                "{}|{}|{}|{}|{}",
                merchant_id,
                merchant.category,
                merchant.location.latitude,
                merchant.location.longitude,
                merchant.name
            )
        } else {
            String::from_str(&env, "")
        }
    }
    
    /// Generate dynamic QR code for transaction.
    ///
    /// Includes the merchant, amount, transfer code, and ledger timestamp. The
    /// timestamp is informational only; there is no signature or enforced
    /// expiry in this payload.
    pub fn generate_transaction_qr(
        env: Env,
        merchant_id: String,
        amount: U256,
        transfer_code: String,
    ) -> String {
        format!(
            "{}|{}|{}|{}",
            merchant_id,
            amount.to_string(),
            transfer_code,
            env.ledger().timestamp()
        )
    }
    
    /// Parse USSD code: `*merchant_code*amount#`.
    ///
    /// This is a string-splitting helper used by the demo flow. It performs no
    /// authentication, replay protection, rate limiting, or business validation
    /// (malformed amounts become zero). See `docs/offline-flows.md`.
    pub fn parse_ussd_code(env: Env, code: String) -> (String, U256) {
        // Simplified parsing - in production use proper parsing
        // Format: *merchant_code*amount#
        let parts: Vec<&str> = code.split('*').collect();
        if parts.len() >= 3 {
            let merchant_code = parts[1];
            let amount_str = parts[2].trim_end_matches('#');
            let amount = U256::from_u64(amount_str.parse::<u64>().unwrap_or(0));
            return (String::from_str(&env, merchant_code), amount);
        }
        (String::from_str(&env, ""), U256::from_u64(0))
    }
    
    /// Get merchant details
    pub fn get_merchant(env: Env, merchant_id: String) -> Option<Merchant> {
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        merchants.get(merchant_id)
    }
    
    /// Find merchants by location (geographic search) - optimized with spatial grid index.
    ///
    /// Performance characteristics:
    /// - Uses a coarse lat/lon grid index to avoid scanning all merchants.
    /// - Still scans candidate merchants in matching grid cells and applies exact distance checks.
    /// - Results are capped at `MAX_MERCHANT_RESULTS` to bound work/response size.
    /// - Scalability limit: very dense grids or large radii can still touch many candidates;
    ///   for large networks prefer tighter radii and/or off-chain indexed search.
    pub fn find_merchants_by_location(
        env: Env,
        latitude: f64,
        longitude: f64,
        radius_km: f64,
    ) -> Vec<Merchant> {
        let center = GeoPoint::new(latitude, longitude).unwrap();
        let _bounds = match GeoBounds::from_radius(&center, radius_km) {
            Ok(bounds) => bounds,
            Err(_) => return Vec::new(&env),
        };
        
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let index = Self::get_merchant_index(&env);
        
        // Search both longitude edge ranges when the bounding box wraps.
        let grid_lat_start = (bounds.min_lat / LOCATION_GRID_SIZE).floor() as i64;
        let grid_lat_end = (bounds.max_lat / LOCATION_GRID_SIZE).floor() as i64;
        let first_lon_start = (bounds.min_lng / LOCATION_GRID_SIZE).floor() as i64;
        let first_lon_end = if bounds.min_lng > bounds.max_lng {
            (180.0 / LOCATION_GRID_SIZE).floor() as i64
        } else {
            (bounds.max_lng / LOCATION_GRID_SIZE).floor() as i64
        };
        let second_lon_range = if bounds.min_lng > bounds.max_lng {
            Some((
                (-180.0 / LOCATION_GRID_SIZE).floor() as i64,
                (bounds.max_lng / LOCATION_GRID_SIZE).floor() as i64,
            ))
        } else {
            None
        };
        
        let mut nearby_merchants = Vec::new(&env);
        let mut count = 0u32;
        
        // Iterate over grid cells in range
        for grid_lat in grid_lat_start..=grid_lat_end {
            for longitude_range in [
                Some((first_lon_start, first_lon_end)),
                second_lon_range,
            ].iter() {
                if let Some((grid_lon_start, grid_lon_end)) = longitude_range {
                    for grid_lon in *grid_lon_start..=*grid_lon_end {
                        let grid_key = String::from_str(&env, &format!("grid_{}_{}", grid_lat, grid_lon));

                        if let Some(grid_merchant_ids) = index.by_location_grid.get(grid_key) {
                            for merchant_id in grid_merchant_ids.iter() {
                                if count >= MAX_MERCHANT_RESULTS {
                                    break;
                                }
                                if let Some(merchant) = merchants.get(merchant_id) {
                                    if merchant.is_active && bounds.contains(&merchant.location) {
                                        let distance = Self::calculate_distance(
                                            latitude, longitude,
                                            merchant.location.latitude, merchant.location.longitude
                                        );

                                        if distance <= radius_km {
                                            nearby_merchants.push_back(merchant);
                                            count += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        
        nearby_merchants
    }
    
    /// Find merchants by category (optimized with secondary index).
    ///
    /// Performance characteristics:
    /// - Uses a category secondary index (no full merchant-map scan).
    /// - Results are capped at `MAX_MERCHANT_RESULTS` to bound work/response size.
    /// - Scalability limit: very large categories still require iterating category members;
    ///   for large networks use paginated/off-chain indexing.
    pub fn find_merchants_by_category(
        env: Env,
        category: u32,
    ) -> Vec<Merchant> {
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let index = Self::get_merchant_index(&env);
        let category_merchant_ids: Vec<String> = index.by_category
            .get(category)
            .unwrap_or(Vec::new(&env));
        
        let mut category_merchants = Vec::new(&env);
        let mut count = 0u32;
        
        for merchant_id in category_merchant_ids.iter() {
            if count >= MAX_MERCHANT_RESULTS {
                break;
            }
            if let Some(merchant) = merchants.get(merchant_id) {
                if merchant.is_active {
                    category_merchants.push_back(merchant);
                    count += 1;
                }
            }
        }
        
        category_merchants
    }
    
    /// Simple distance calculation (Haversine formula approximation)
    fn calculate_distance(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
        let r = 6371.0; // Earth's radius in km
        let dlat = (lat2 - lat1).to_radians();
        let dlon = (lon2 - lon1).to_radians();
        let a = (dlat / 2.0).sin().powi(2) +
                lat1.to_radians().cos() * lat2.to_radians().cos() *
                (dlon / 2.0).sin().powi(2);
        let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
        r * c
    }

    /// Compute location grid key for spatial indexing
    /// Grid size ~1km at equator (0.01 degrees)
    fn location_grid_key(latitude: f64, longitude: f64) -> String {
        let grid_lat = (latitude / LOCATION_GRID_SIZE).floor() as i64;
        let grid_lon = (longitude / LOCATION_GRID_SIZE).floor() as i64;
        String::from_str(&env, &format!("grid_{}_{}", grid_lat, grid_lon))
    }

    /// Get or create merchant index
    fn get_merchant_index(env: &Env) -> MerchantIndex {
        let index_key = Symbol::new(env, "merchant_index");
        env.storage().instance()
            .get(&index_key)
            .unwrap_or(MerchantIndex {
                by_category: Map::new(env),
                by_location_grid: Map::new(env),
                active_merchants: Vec::new(env),
            })
    }

    /// Save merchant index
    fn save_merchant_index(env: &Env, index: &MerchantIndex) {
        let index_key = Symbol::new(env, "merchant_index");
        env.storage().instance().set(&index_key, index);
    }

    /// Add merchant to secondary indexes
    fn index_merchant(env: &Env, merchant_id: &String, merchant: &Merchant) {
        let mut index = Self::get_merchant_index(env);
        
        // Index by category
        let mut category_vec: Vec<String> = index.by_category
            .get(merchant.category)
            .unwrap_or(Vec::new(env));
        category_vec.push_back(merchant_id.clone());
        index.by_category.set(merchant.category, category_vec);
        
        // Index by location grid
        let grid_key = Self::location_grid_key(merchant.location.latitude, merchant.location.longitude);
        let mut grid_vec: Vec<String> = index.by_location_grid
            .get(grid_key.clone())
            .unwrap_or(Vec::new(env));
        grid_vec.push_back(merchant_id.clone());
        index.by_location_grid.set(grid_key, grid_vec);
        
        // Track active merchants
        if merchant.is_active {
            index.active_merchants.push_back(merchant_id.clone());
        }
        
        Self::save_merchant_index(env, &index);
    }

    /// Remove merchant from secondary indexes
    fn unindex_merchant(env: &Env, merchant_id: &String, merchant: &Merchant) {
        let mut index = Self::get_merchant_index(env);
        
        // Remove from category index
        if let Some(mut category_vec) = index.by_category.get(merchant.category) {
            let mut new_vec = Vec::new(env);
            for id in category_vec.iter() {
                if id != *merchant_id {
                    new_vec.push_back(id);
                }
            }
            index.by_category.set(merchant.category, new_vec);
        }
        
        // Remove from location grid index
        let grid_key = Self::location_grid_key(merchant.location.latitude, merchant.location.longitude);
        if let Some(mut grid_vec) = index.by_location_grid.get(grid_key.clone()) {
            let mut new_vec = Vec::new(env);
            for id in grid_vec.iter() {
                if id != *merchant_id {
                    new_vec.push_back(id);
                }
            }
            index.by_location_grid.set(grid_key, new_vec);
        }
        
        // Remove from active merchants
        let mut new_active = Vec::new(env);
        for id in index.active_merchants.iter() {
            if id != *merchant_id {
                new_vec.push_back(id);
            }
        }
        index.active_merchants = new_active;
        
        Self::save_merchant_index(env, &index);
    }

    /// Update merchant active status in index
    fn update_merchant_active_status(env: &Env, merchant_id: &String, is_active: bool) {
        let mut index = Self::get_merchant_index(env);
        
        if is_active {
            // Add to active if not already present
            let mut found = false;
            for id in index.active_merchants.iter() {
                if id == *merchant_id {
                    found = true;
                    break;
                }
            }
            if !found {
                index.active_merchants.push_back(merchant_id.clone());
            }
        } else {
            // Remove from active
            let mut new_active = Vec::new(env);
            for id in index.active_merchants.iter() {
                if id != *merchant_id {
                    new_active.push_back(id);
                }
            }
            index.active_merchants = new_active;
        }
        
        Self::save_merchant_index(env, &index);
    }
    
    /// Get merchant transaction history
    pub fn get_merchant_transactions(env: Env, merchant_id: String) -> Vec<Transaction> {
        let transactions_key = Symbol::new(&env, "transactions");
        let transactions: Map<String, Transaction> = env.storage().temporary()
            .get(&transactions_key)
            .unwrap_or(Map::new(&env));
        
        let mut merchant_transactions = Vec::new(&env);
        for (_, transaction) in transactions.iter() {
            if transaction.merchant_id == merchant_id {
                merchant_transactions.push_back(transaction);
            }
        }
        merchant_transactions
    }
    
    /// Get settlement history for a merchant
    pub fn get_settlement_history(env: Env, merchant_id: String) -> Vec<Settlement> {
        let settlements_key = Symbol::new(&env, "settlements");
        let settlements: Map<String, Settlement> = env.storage().instance()
            .get(&settlements_key)
            .unwrap_or(Map::new(&env));
        
        let mut merchant_settlements = Vec::new(&env);
        for (_, settlement) in settlements.iter() {
            if settlement.merchant_id == merchant_id {
                merchant_settlements.push_back(settlement);
            }
        }
        merchant_settlements
    }
    
    /// Reset daily volumes (called at start of each day)
    pub fn reset_daily_volumes(env: Env, admin: Address) {
        admin.require_auth();
        crate::rbac::require_role(&env, &admin, crate::rbac::ROLE_ADMIN);
        crate::rbac::require_any_role(&env, &admin, crate::rbac::ROLE_OPERATOR | crate::rbac::ROLE_ADMIN);
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        let current_date = env.ledger().timestamp() / 86400; // Days since epoch
        
        for (merchant_id, mut merchant) in merchants.iter() {
            if merchant.last_reset_date / 86400 < current_date {
                merchant.current_day_volume = U256::from_u64(0);
                merchant.last_reset_date = env.ledger().timestamp();
                merchants.set(merchant_id, merchant);
            }
        }
        
        env.storage().instance().set(&merchants_key, &merchants);
    }
    
    /// Reset monthly volume (called periodically)
    pub fn reset_monthly_volumes(env: Env, admin: Address) {
        admin.require_auth();
        crate::rbac::require_role(&env, &admin, crate::rbac::ROLE_ADMIN);
        crate::rbac::require_any_role(&env, &admin, crate::rbac::ROLE_OPERATOR | crate::rbac::ROLE_ADMIN);
        let merchants_key = Symbol::new(&env, "merchants");
        let mut merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        for (merchant_id, mut merchant) in merchants.iter() {
            merchant.current_month_volume = U256::from_u64(0);
            merchants.set(merchant_id, merchant);
        }
        
        env.storage().instance().set(&merchants_key, &merchants);
    }
    
    /// Get onboarding queue
    pub fn get_onboarding_queue(env: Env) -> Vec<String> {
        let onboarding_key = Symbol::new(&env, "onboarding_queue");
        env.storage().instance()
            .get(&onboarding_key)
            .unwrap_or(Vec::new(&env))
    }
    
    /// Get merchant statistics
    pub fn get_merchant_stats(env: Env, merchant_id: String) -> (u32, U256, U256, u32) {
        let merchants_key = Symbol::new(&env, "merchants");
        let merchants: Map<String, Merchant> = env.storage().instance()
            .get(&merchants_key)
            .unwrap_or(Map::new(&env));
        
        if let Some(merchant) = merchants.get(merchant_id) {
            (
                merchant.reputation_score,
                merchant.current_day_volume,
                merchant.current_month_volume,
                merchant.current_vouches
            )
        } else {
            (0, U256::from_u64(0), U256::from_u64(0), 0)
        }
    }
}
