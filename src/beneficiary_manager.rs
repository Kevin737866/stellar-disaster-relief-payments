//! Beneficiary identity, recovery-code, and offline access restoration.
//!
//! Operational guarantees, expiry rules, reconciliation steps, and remaining
//! abuse-resistance gaps are documented in `docs/offline-flows.md`.
//!
//! Module-level security posture:
//! - **Recovery codes (#124)** are derived with a per-code random salt:
//!   `code_hash = SHA-256(salt || beneficiary_id || index)`. The salt is
//!   generated on-chain from the `unique_id` nonce/sequence entropy pool and
//!   the raw secret is returned once to the registering NGO. Remaining
//!   assumptions (on-chain salt visibility, SDK format alignment) are listed
//!   in `docs/offline-flows.md`.
//! - **Location updates (#123)** are rate-limited and policy-gated. An
//!   admin-settable flag can require NGO corroboration for a location
//!   change, and every accepted change publishes an event carrying the
//!   beneficiary id, previous location, new location, and whether it was
//!   corroborated.
//! - **Geofence checks (#122)** use the f64 Haversine helpers in
//!   `crate::geo` (`GeoPoint::distance_to`, `GeofenceZone::contains`), giving
//!   metre-level accuracy with an **inclusive** zone boundary. The legacy
//!   scaled-integer (1e6 microdegree) input path remains supported via
//!   `GeoPoint::from_scaled_i64`.

use soroban_sdk::{contract, contractimpl, Address, Bytes, Env, Symbol, String, Vec, Map, U256, BytesN, panic_with_error};
use crate::unique_id::*;
use crate::rbac::{self, ROLE_NGO, ROLE_ADMIN};
use crate::geo::{GeoPoint, GeofenceZone as StdGeofenceZone};

#[contract]
pub struct BeneficiaryManager;

/// On-chain pseudonymous identity record for a displaced person.
///
/// # Privacy model
/// - `id_hash`: SHA-256 hash of an operator-defined stable identifier.
///   The raw identifier is **never** stored on-chain.  Readable by any
///   ledger observer, but not reversible to a real name.
/// - `creation_factors`: Each factor stores only a SHA-256 `factor_hash`
///   and metadata (type, weight, verifier).  Raw factor values (possession
///   items, behavioural patterns) are **never** stored on-chain.
/// - `camp_location`: Use camp-level granularity (e.g. "Camp Alpha, Zone 3").
///   Never store GPS coordinates or street addresses here.
/// - `duress_pin_hash`: SHA-256 hash of a decoy PIN for safety.  Raw PIN
///   is **never** stored on-chain.
/// - `temporary_credentials`: Each credential stores a `credential_hash` and
///   a `device_fingerprint` string.  Use a randomly generated device token
///   (not IMEI, hardware serial, or user-agent) as the fingerprint value.
///   Rotate on credential expiry.
#[derive(Clone)]
pub struct BeneficiaryIdentity {
    pub id_hash: BytesN<32>, // SHA-256 pseudonymous identifier — raw value never stored on-chain
    pub creation_factors: Vec<IdentityFactor>,
    pub recovery_contacts: Vec<Address>,
    pub trust_score: u32, // 0–100 computed from behavioural patterns; no raw behaviour stored
    pub camp_location: String, // Use camp-level granularity only; no precise GPS coordinates
    pub created_at: u64,
    pub last_verified: u64,
    pub wallet_address: Address,
    pub is_active: bool,
    pub duress_pin_hash: Option<BytesN<32>>, // SHA-256 hash of decoy PIN; raw PIN never stored
    pub geofence_zones: Vec<GeofenceZone>,
    pub temporary_credentials: Vec<TemporaryCredential>,
    // Disbursement/transfer linkage - track associated records
    pub disbursement_ids: Vec<String>,
    pub transfer_ids: Vec<String>,
}

/// Public-facing beneficiary profile stored on-chain.
///
/// # Privacy model
/// - `name`: Stored as plain text on-chain; readable by any ledger observer.
///   Operators should use a family-unit code (e.g. "FAM-DR-0042") rather
///   than a real full name.  Real-name mappings must be kept off-chain.
/// - `location`: Use camp-level granularity.  Do not store precise GPS
///   coordinates, street addresses, or personally identifying location data.
/// - `wallet_address`: Stellar public key — pseudonymous but linkable across
///   transactions.
/// - `verification_factors`: Only factor type and weight are stored on-chain.
///   Raw factor values are **never** stored on-chain.
/// - `trust_score`: 0–100 aggregate score derived from behavioural patterns.
///   No raw behavioural data is stored on-chain.
/// - `identity`: When present, links to the pseudonymous `BeneficiaryIdentity`
///   record which stores hashed factors only.
#[derive(Clone)]
pub struct BeneficiaryProfile {
    pub id: String,
    pub name: String,       // Use family-unit code in production; real name kept off-chain
    pub disaster_id: String,
    pub location: String,   // Camp-level granularity only; no precise GPS/street data
    pub registration_date: u64,
    pub last_verified: u64,
    pub verification_factors: Vec<VerificationFactor>, // Type + weight only; raw values off-chain
    pub wallet_address: Address,
    pub is_active: bool,
    pub family_size: u32,
    pub special_needs: Vec<String>, // Use category codes (e.g. "medical"); no free-text PII
    pub trust_score: u32,           // 0–100 aggregate; no raw behavioural data on-chain
    pub identity_hash: Option<BytesN<32>>, // Links to the hashed-factor BeneficiaryIdentity record
}

/// An individual identity factor stored on-chain.
///
/// # Privacy model
/// - `factor_hash`: SHA-256 (via `sha2` crate) of the raw factor value.
///   The raw value (e.g. a possession item description, a social voucher
///   identifier) is **never** stored on-chain.
/// - `factor_type`: Plain string label — use defined codes only:
///   `"knowledge"`, `"possession"`, `"social"`, `"behavioral"`, `"institutional"`.
///   Do not use free-text descriptions that could identify the beneficiary.
/// - `verifier`: Optional Stellar address of the NGO worker or community
///   member who verified this factor.  Readable by any ledger observer.
#[derive(Clone)]
pub struct IdentityFactor {
    pub factor_type: String, // Code: "knowledge" | "possession" | "social" | "behavioral" | "institutional"
    pub factor_hash: BytesN<32>, // SHA-256 of raw value — raw value never stored on-chain
    pub weight: u32,
    pub verified_at: u64,
    pub verifier: Option<Address>, // NGO worker or community member; readable by ledger observers
}

#[derive(Clone)]
pub struct VerificationFactor {
    pub factor_type: String, // "possession", "behavioral", "social"
    pub value: String,
    pub weight: u32,
    pub verified_at: u64,
}

/// A single-use recovery code for offline access restoration.
///
/// # Derivation (#124)
///
/// `code_hash` is `SHA-256(salt || beneficiary_id || index)` where `salt` is a
/// per-code random value drawn from the `unique_id` nonce/sequence entropy
/// pool. The hash therefore cannot be recomputed from public, predictable
/// inputs (beneficiary id and index) alone. The raw secret handed to the
/// beneficiary is the salt string itself; `restore_access` re-derives the
/// hash from the presented secret plus the stored `beneficiary_id`/`index`.
///
/// The salt is stored on-chain next to the hash, so a ledger observer with
/// read access can reconstruct the code value; treat the on-chain record as
/// the delivery/audit handle, not as a secret store. Production deployments
/// should generate codes off-chain and persist hashes only (see
/// `docs/offline-flows.md`, known gaps).
#[derive(Clone)]
pub struct RecoveryCode {
    pub beneficiary_id: String,
    pub salt: String,      // Random per-code salt used in the hash derivation
    pub index: u32,        // Position of this code within the generated set
    pub code_hash: BytesN<32>,
    pub created_at: u64,
    pub expires_at: u64,
    pub is_used: bool,
}

/// A short-lived credential tied to a shared device.
///
/// # Privacy model
/// - `credential_hash`: SHA-256 hash; raw credential value never stored.
/// - `device_fingerprint`: MUST be a randomly generated opaque token (e.g.
///   UUID assigned at registration time).  Never use IMEI, hardware serial
///   numbers, MAC addresses, IP addresses, or browser user-agent strings.
///   Rotate this value whenever the credential expires or the device changes
///   hands.
#[derive(Clone)]
pub struct TemporaryCredential {
    pub credential_hash: BytesN<32>,
    pub created_at: u64,
    pub expires_at: u64,
    pub device_fingerprint: String, // Opaque token (e.g. UUID) — never hardware IDs or PII
    pub is_active: bool,
}

/// Use standardized GeofenceZone from geo module
/// Type alias for backward compatibility
pub type GeofenceZone = StdGeofenceZone;

/// Minimum ledger seconds between location changes for the same beneficiary
/// (#123). One change per 24 hours by default; operators can tighten or relax
/// this with [`BeneficiaryManager::set_location_rate_limit`].
pub const DEFAULT_LOCATION_UPDATE_MIN_INTERVAL_SECS: u64 = 86_400;

/// Per-beneficiary timestamp of the most recent accepted location change.
const LOCATION_UPDATE_TS_KEY: &str = "location_update_ts";

/// Admin-settable flag: when `true`, location changes need NGO corroboration.
const LOCATION_CORROBORATION_REQUIRED_KEY: &str = "location_corroboration_required";

/// Admin-settable minimum interval (ledger seconds) between location changes.
const LOCATION_RATE_LIMIT_KEY: &str = "location_rate_limit_secs";

/// Complete beneficiary view combining the stored operational profile with the
/// canonical pseudonymous identity record.
///
/// This is the recommended way to access beneficiary data.
#[derive(Clone)]
pub struct BeneficiaryComplete {
    pub profile: BeneficiaryProfile,
    pub identity: Option<BeneficiaryIdentity>,
}

#[derive(Clone)]
pub struct SocialRecoveryRequest {
    pub beneficiary_id_hash: BytesN<32>,
    pub new_wallet: Address,
    pub approvals: Vec<Address>,
    pub required_approvals: u32,
    pub created_at: u64,
    pub expires_at: u64,
    pub is_completed: bool,
}

#[contractimpl]
impl BeneficiaryManager {
    /// Register a displaced person without traditional ID
    /// Creates both a BeneficiaryProfile (operational view) and BeneficiaryIdentity (canonical identity)
    pub fn register_beneficiary(
        env: Env,
        registrar: Address,
        beneficiary_id: String,
        name: String,
        disaster_id: String,
        location: String,
        wallet_address: Address,
        family_size: u32,
        special_needs: Vec<String>,
        verification_factors: Vec<VerificationFactor>,
    ) -> Vec<String> {
        registrar.require_auth();
        rbac::require_role(&env, &registrar, ROLE_NGO);
        
        // Check for duplicate registrations
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        if beneficiaries.contains_key(beneficiary_id.clone()) {
            panic_with_error!(&env, "Beneficiary already registered");
        }
        
        // Generate identity hash from verification factors (using unique_id module)
        let identity_factors: Vec<IdentityFactor> = verification_factors.iter().map(|vf| {
            IdentityFactor {
                factor_type: vf.factor_type.clone(),
                factor_hash: Self::hash_verification_factor(&env, &vf),
                weight: vf.weight,
                verified_at: vf.verified_at,
                verifier: None,
            }
        }).collect();
        
        // Create canonical identity (single source of truth)
        let identity_hash = generate_unique_id(&env, "ben_id", Some(&registrar));
        // Convert to BytesN<32> for identity hash
        let id_bytes = env.crypto().sha256(&identity_hash.to_string().into());
        let id_hash: BytesN<32> = BytesN::from_array(&env, &id_bytes.to_array());
        
        let identity = BeneficiaryIdentity {
            id_hash: id_hash.clone(),
            creation_factors: identity_factors,
            recovery_contacts: Vec::new(&env),
            trust_score: 50, // Initial trust score
            camp_location: location.clone(),
            created_at: env.ledger().timestamp(),
            last_verified: env.ledger().timestamp(),
            wallet_address: wallet_address.clone(),
            is_active: true,
            duress_pin_hash: None,
            geofence_zones: Vec::new(&env),
            temporary_credentials: Vec::new(&env),
            disbursement_ids: Vec::new(&env),
            transfer_ids: Vec::new(&env),
        };
        
        // Store identity (persistent for long-term)
        let identities_key = Symbol::new(&env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        identities.set(id_hash.clone(), identity);
        env.storage().persistent().set(&identities_key, &identities);
        
        // Create beneficiary profile referencing the identity
        let profile = BeneficiaryProfile {
            id: beneficiary_id.clone(),
            name,
            disaster_id,
            location,
            registration_date: env.ledger().timestamp(),
            last_verified: env.ledger().timestamp(),
            identity_hash: Some(id_hash.clone()),
            verification_factors,
            is_active: true,
            family_size,
            special_needs,
            trust_score: 50, // Deprecated: kept for backward compatibility
            wallet_address: wallet_address.clone(), // Deprecated: kept for backward compatibility
        };
        
        beneficiaries.set(beneficiary_id.clone(), profile);
        env.storage().instance().set(&beneficiaries_key, &beneficiaries);
        
        // Emit registration event
        env.events().publish(
            (Symbol::new(&env, "beneficiary"), Symbol::new(&env, "registered")),
            (beneficiary_id.clone(), wallet_address),
        );

        // Generate recovery codes for account restoration and hand the raw
        // secrets (the per-code salts) back to the registering NGO for
        // off-band delivery to the beneficiary (#124).
        Self::generate_recovery_codes(&env, beneficiary_id)
    }

    /// Generate recovery codes for offline access restoration.
    ///
    /// Three single-use codes are stored with 30/60/90-day expiry. Each code
    /// hash is `SHA-256(salt || beneficiary_id || index)` where the salt is a
    /// fresh random value per code (#124), so hashes are not derivable from
    /// public beneficiary data. Returns the three raw secrets (salt strings)
    /// in index order for off-band delivery.
    fn generate_recovery_codes(env: &Env, beneficiary_id: String) -> Vec<String> {
        let recovery_key = Symbol::new(env, "recovery_codes");
        let mut recovery_codes: Map<String, Vec<RecoveryCode>> = env.storage().instance()
            .get(&recovery_key)
            .unwrap_or(Map::new(env));
        
        let mut codes = Vec::new(env);
        let mut secrets = Vec::new(env);
        let current_time = env.ledger().timestamp();
        
        // Generate 3 recovery codes with different expiry times
        for i in 0..3u32 {
            let salt = Self::generate_recovery_salt(env);
            let code_hash = Self::derive_recovery_code_hash(env, &salt, &beneficiary_id, i);
            let recovery_code = RecoveryCode {
                beneficiary_id: beneficiary_id.clone(),
                salt: salt.clone(),
                index: i,
                code_hash,
                created_at: current_time,
                expires_at: current_time + (86_400u64 * (i as u64 + 1) * 30), // 30, 60, 90 days
                is_used: false,
            };
            codes.push_back(recovery_code);
            secrets.push_back(salt);
        }
        
        recovery_codes.set(beneficiary_id, codes);
        env.storage().instance().set(&recovery_key, &recovery_codes);

        secrets
    }

    /// Draw a fresh random salt for a recovery code.
    ///
    /// Uses the same entropy pool as every other on-chain identifier in this
    /// crate: the monotonic ledger sequence plus a per-contract nonce that
    /// increments on every call (`crate::unique_id`). Two codes minted for the
    /// same beneficiary and index therefore never share a salt.
    fn generate_recovery_salt(env: &Env) -> String {
        generate_unique_id(env, "rcv_salt", None)
    }

    /// Salted recovery-code hash: `SHA-256(salt || beneficiary_id || index)`.
    ///
    /// Exposed as a contract entry point so operators and tests can verify the
    /// derivation (e.g. that different salts or beneficiary ids yield
    /// different hashes) without touching contract storage (#124).
    pub fn recovery_code_hash(env: Env, salt: String, beneficiary_id: String, index: u32) -> BytesN<32> {
        Self::derive_recovery_code_hash(&env, &salt, &beneficiary_id, index)
    }

    /// Byte-exact derivation of the recovery-code hash.
    ///
    /// The preimage is the raw concatenation `salt || '|' || beneficiary_id
    /// || '|' || index` (the `'|'` separators keep adjacent fields from
    /// bleeding into each other) hashed with the host SHA-256.
    fn derive_recovery_code_hash(env: &Env, salt: &String, beneficiary_id: &String, index: u32) -> BytesN<32> {
        let mut data = Bytes::new(env);
        for byte in salt.to_string().as_bytes() {
            data.push_back(*byte);
        }
        data.push_back(b'|');
        for byte in beneficiary_id.to_string().as_bytes() {
            data.push_back(*byte);
        }
        data.push_back(b'|');
        for byte in index.to_string().as_bytes() {
            data.push_back(*byte);
        }
        env.crypto().sha256(&data)
    }

    /// Hash a verification factor for identity linkage
    fn hash_verification_factor(env: &Env, factor: &VerificationFactor) -> BytesN<32> {
        use soroban_sdk::crypto::sha256;
        let mut data = Vec::new(env);
        data.push_back(factor.factor_type.clone());
        data.push_back(factor.value.clone());
        data.push_back(String::from_str(env, &factor.weight.to_string()));
        sha256(&data.to_string().into())
    }

    /// Verify beneficiary using behavioral/possession factors
    pub fn verify_beneficiary(
        env: Env,
        verifier: Address,
        beneficiary_id: String,
        provided_factors: Vec<VerificationFactor>,
    ) -> bool {
        verifier.require_auth();
        crate::rbac::require_any_role(&env, &verifier, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        let mut profile = match beneficiaries.get(beneficiary_id.clone()) {
            Some(p) => p,
            None => return false,
        };
        
        // Calculate verification score
        let mut total_weight = 0u32;
        let mut matched_weight = 0u32;
        
        for stored_factor in profile.verification_factors.iter() {
            total_weight += stored_factor.weight;
            
            for provided_factor in provided_factors.iter() {
                if stored_factor.factor_type == provided_factor.factor_type 
                    && stored_factor.value == provided_factor.value {
                    matched_weight += stored_factor.weight;
                    break;
                }
            }
        }
        
        let verification_score = if total_weight > 0 {
            (matched_weight * 100) / total_weight
        } else {
            0
        };
        
        // Update trust score in BOTH profile (deprecated field) AND identity (canonical)
        if verification_score >= 70 {
            // Update deprecated field in profile for backward compatibility
            profile.trust_score = (profile.trust_score + 10).min(100);
            profile.last_verified = env.ledger().timestamp();
            beneficiaries.set(beneficiary_id.clone(), profile.clone());
            env.storage().instance().set(&beneficiaries_key, &beneficiaries);
            
            // Update canonical identity if exists
            if let Some(id_hash) = profile.identity_hash {
                Self::update_identity_trust_score(&env, &id_hash, 10);
            }
            true
        } else {
            profile.trust_score = profile.trust_score.saturating_sub(5);
            profile.last_verified = env.ledger().timestamp();
            beneficiaries.set(beneficiary_id.clone(), profile.clone());
            env.storage().instance().set(&beneficiaries_key, &beneficiaries);
            
            // Update canonical identity if exists
            if let Some(id_hash) = profile.identity_hash {
                Self::update_identity_trust_score(&env, &id_hash, -5);
            }
            false
        }
    }

    /// Restore access using a recovery code.
    ///
    /// The caller presents the raw secret (the per-code salt issued at
    /// registration). The contract re-derives
    /// `SHA-256(secret || beneficiary_id || index)` from the stored
    /// `beneficiary_id`/`index` of each outstanding code and accepts the
    /// first unused, unexpired match (#124).
    /// Updates BOTH profile (deprecated wallet_address) AND identity (canonical wallet_address)
    pub fn restore_access(
        env: Env,
        beneficiary_id: String,
        recovery_secret: String,
        new_wallet: Address,
    ) -> bool {
        new_wallet.require_auth();
        let recovery_key = Symbol::new(&env, "recovery_codes");
        let mut recovery_codes: Map<String, Vec<RecoveryCode>> = env.storage().instance()
            .get(&recovery_key)
            .unwrap_or(Map::new(&env));
        
        let current_time = env.ledger().timestamp();
        
        if let Some(mut codes) = recovery_codes.get(beneficiary_id.clone()) {
            let mut used_index: Option<u32> = None;
            for idx in 0..codes.len() {
                let mut code = codes.get(idx).unwrap();
                let expected_hash = Self::derive_recovery_code_hash(
                    &env,
                    &recovery_secret,
                    &code.beneficiary_id,
                    code.index,
                );
                if code.code_hash == expected_hash
                    && !code.is_used
                    && current_time <= code.expires_at {

                    // Mark code as used and persist the whole set so the
                    // single-use guarantee survives this transaction.
                    code.is_used = true;
                    codes.set(idx, code);
                    used_index = Some(idx);

                    // Update beneficiary wallet address in profile (deprecated field)
                    let beneficiaries_key = Symbol::new(&env, "beneficiaries");
                    let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
                        .get(&beneficiaries_key)
                        .unwrap_or(Map::new(&env));

                    if let Some(mut profile) = beneficiaries.get(beneficiary_id.clone()) {
                        profile.wallet_address = new_wallet.clone(); // Deprecated
                        profile.last_verified = current_time;
                        beneficiaries.set(beneficiary_id.clone(), profile.clone());
                        env.storage().instance().set(&beneficiaries_key, &beneficiaries);

                        // Update canonical identity
                        if let Some(id_hash) = profile.identity_hash {
                            Self::update_identity_wallet(&env, &id_hash, &new_wallet);
                        }
                    }

                    break;
                }
            }

            if used_index.is_some() {
                recovery_codes.set(beneficiary_id.clone(), codes);
                env.storage().instance().set(&recovery_key, &recovery_codes);
                return true;
            }
        }

        false
    }

    /// Get beneficiary profile
    pub fn get_beneficiary(env: Env, beneficiary_id: String) -> Option<BeneficiaryProfile> {
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        beneficiaries.get(beneficiary_id)
    }

    /// List beneficiaries by disaster
    pub fn list_beneficiaries_by_disaster(env: Env, disaster_id: String) -> Vec<BeneficiaryProfile> {
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        let mut result = Vec::new(&env);
        for (_, profile) in beneficiaries.iter() {
            if profile.disaster_id == disaster_id && profile.is_active {
                result.push_back(profile);
            }
        }
        result
    }

    /// List beneficiaries by disaster with cursor-based pagination.
    ///
    /// Cursor is split into two parameters to avoid string parsing in the
    /// no_std Soroban environment:
    ///   - `cursor_ts`  – `registration_date` of the last item on the previous
    ///                    page (pass `0` for the first page).
    ///   - `cursor_id`  – `id` of the last item on the previous page (pass an
    ///                    empty string for the first page).
    ///
    /// Results are ordered by (registration_date ASC, id ASC) for stable
    /// ordering even when new registrations arrive between pages.
    ///
    /// `limit` is clamped to [1, 100].  Returns the page of profiles plus the
    /// cursor values to use for the next call (`next_ts == 0` and
    /// `next_id.is_empty()` means no more data).
    pub fn list_beneficiaries_paginated(
        env: Env,
        disaster_id: String,
        cursor_ts: u64,
        cursor_id: String,
        limit: u32,
    ) -> (Vec<BeneficiaryProfile>, u64, String) {
        // Validate and clamp limit
        let page_size = if limit == 0 { 20 } else if limit > 100 { 100 } else { limit };

        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));

        // Collect matching profiles into a sortable Vec
        let mut all: Vec<BeneficiaryProfile> = Vec::new(&env);
        for (_, profile) in beneficiaries.iter() {
            if profile.disaster_id == disaster_id && profile.is_active {
                all.push_back(profile);
            }
        }

        // Sort by (registration_date ASC, id ASC) for stable ordering.
        // Soroban Vec doesn't have sort_by, so we use insertion sort
        // (dataset sizes are bounded by contract storage limits).
        let len = all.len();
        for i in 1..len {
            let mut j = i;
            while j > 0 {
                let a = all.get(j - 1).unwrap();
                let b = all.get(j).unwrap();
                let swap = if a.registration_date != b.registration_date {
                    a.registration_date > b.registration_date
                } else {
                    a.id > b.id
                };
                if swap {
                    all.set(j - 1, b.clone());
                    all.set(j, a.clone());
                    j -= 1;
                } else {
                    break;
                }
            }
        }

        // Determine whether we are on the first page
        let empty_id = String::from_str(&env, "");
        let is_first_page = cursor_ts == 0 && cursor_id == empty_id;

        // Skip entries up to and including the cursor position
        let mut page: Vec<BeneficiaryProfile> = Vec::new(&env);
        let mut past_cursor = is_first_page;

        for profile in all.iter() {
            if !past_cursor {
                if profile.registration_date == cursor_ts && profile.id == cursor_id {
                    past_cursor = true;
                }
                continue;
            }
            page.push_back(profile.clone());
            if page.len() >= page_size {
                break;
            }
        }

        // Return next cursor from the last item in the page, or (0, "") if done
        if page.len() < page_size {
            (page, 0u64, empty_id)
        } else {
            let last = page.get(page.len() - 1).unwrap();
            (page, last.registration_date, last.id.clone())
        }
    }

    /// Update beneficiary location (for tracking displacement).
    ///
    /// Abuse-resistance controls (#123) on top of the existing authentication
    /// (beneficiary signature + `ROLE_RECIPIENT` + wallet ownership):
    ///
    /// 1. **Rate limit** — a second change for the same beneficiary within the
    ///    configured minimum interval (default 24h,
    ///    [`DEFAULT_LOCATION_UPDATE_MIN_INTERVAL_SECS`]) panics.
    /// 2. **Corroboration policy** — when the admin-settable flag is enabled,
    ///    the change must carry a corroborator address that signs the
    ///    transaction and holds `ROLE_NGO`.
    /// 3. **Observable event log** — every accepted change publishes
    ///    `("beneficiary", "location_updated")` with the beneficiary id, the
    ///    previous location, the new location, and whether the change was
    ///    corroborated.
    pub fn update_location(
        env: Env,
        beneficiary: Address,
        beneficiary_id: String,
        new_location: String,
        corroborator: Option<Address>,
    ) {
        beneficiary.require_auth();
        crate::rbac::require_role(&env, &beneficiary, crate::rbac::ROLE_RECIPIENT);

        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));

        if let Some(mut profile) = beneficiaries.get(beneficiary_id.clone()) {
            if profile.wallet_address != beneficiary {
                panic!("Unauthorized: caller is not the beneficiary");
            }

            // Policy gate: optionally require an NGO-corroborated change.
            let corroboration_required: bool = env.storage().instance()
                .get(&Symbol::new(&env, LOCATION_CORROBORATION_REQUIRED_KEY))
                .unwrap_or(false);
            let mut corroborated = false;
            if corroboration_required {
                match corroborator {
                    Some(corr) => {
                        corr.require_auth();
                        crate::rbac::require_role(&env, &corr, crate::rbac::ROLE_NGO);
                        corroborated = true;
                    }
                    None => panic_with_error!(&env, "Location update requires NGO corroboration"),
                }
            }

            // Rate limit: at most one accepted change per interval.
            let ts_key = Symbol::new(&env, LOCATION_UPDATE_TS_KEY);
            let mut update_ts: Map<String, u64> = env.storage().instance()
                .get(&ts_key)
                .unwrap_or(Map::new(&env));
            let now = env.ledger().timestamp();
            let min_interval: u64 = env.storage().instance()
                .get(&Symbol::new(&env, LOCATION_RATE_LIMIT_KEY))
                .unwrap_or(DEFAULT_LOCATION_UPDATE_MIN_INTERVAL_SECS);
            if let Some(last) = update_ts.get(beneficiary_id.clone()) {
                if now < last.saturating_add(min_interval) {
                    panic_with_error!(&env, "Location update rate limit exceeded");
                }
            }

            let previous_location = profile.location.clone();
            profile.location = new_location.clone();
            profile.last_verified = now;
            beneficiaries.set(beneficiary_id.clone(), profile);
            env.storage().instance().set(&beneficiaries_key, &beneficiaries);

            update_ts.set(beneficiary_id.clone(), now);
            env.storage().instance().set(&ts_key, &update_ts);

            env.events().publish(
                (Symbol::new(&env, "beneficiary"), Symbol::new(&env, "location_updated")),
                (beneficiary_id, previous_location, new_location, corroborated),
            );
        }
    }

    /// Enable or disable the corroboration requirement for location changes.
    ///
    /// Part of the #123 policy hook: when `required` is `true`, every
    /// [`BeneficiaryManager::update_location`] call must carry an NGO
    /// corroborator. Admin-only.
    pub fn set_location_corroboration_required(env: Env, admin: Address, required: bool) {
        admin.require_auth();
        rbac::require_role(&env, &admin, ROLE_ADMIN);
        env.storage().instance()
            .set(&Symbol::new(&env, LOCATION_CORROBORATION_REQUIRED_KEY), &required);
    }

    /// Set the minimum interval (ledger seconds) between location changes.
    ///
    /// Part of the #123 policy hook. Values are clamped to at least one
    /// ledger second so the rate limit can never be disabled by passing a
    /// zero. Admin-only.
    pub fn set_location_rate_limit(env: Env, admin: Address, min_interval_secs: u64) {
        admin.require_auth();
        rbac::require_role(&env, &admin, ROLE_ADMIN);
        let clamped = min_interval_secs.max(1);
        env.storage().instance()
            .set(&Symbol::new(&env, LOCATION_RATE_LIMIT_KEY), &clamped);
    }

    /// Read the location-change policy: (corroboration required, minimum
    /// interval seconds). Exposed for operators and tests (#123).
    pub fn get_location_policy(env: Env) -> (bool, u64) {
        let required: bool = env.storage().instance()
            .get(&Symbol::new(&env, LOCATION_CORROBORATION_REQUIRED_KEY))
            .unwrap_or(false);
        let min_interval: u64 = env.storage().instance()
            .get(&Symbol::new(&env, LOCATION_RATE_LIMIT_KEY))
            .unwrap_or(DEFAULT_LOCATION_UPDATE_MIN_INTERVAL_SECS);
        (required, min_interval)
    }

    /// Deactivate beneficiary (e.g., when they leave the program)
    pub fn deactivate_beneficiary(env: Env, admin: Address, beneficiary_id: String) {
        admin.require_auth();
        rbac::require_role(&env, &admin, ROLE_ADMIN);
        
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        if let Some(mut profile) = beneficiaries.get(beneficiary_id.clone()) {
            profile.is_active = false;
            
            // Sync deactivation to identity if present
            if let Some(id_hash) = &profile.identity_hash {
                Self::update_identity_active_state(&env, id_hash, false);
            }
            
            beneficiaries.set(beneficiary_id.clone(), profile);
            env.storage().instance().set(&beneficiaries_key, &beneficiaries);

            env.events().publish(
                (Symbol::new(&env, "beneficiary"), Symbol::new(&env, "deactivated")),
                (beneficiary_id, admin),
            );
        }
    }

    /// Reactivate a previously deactivated beneficiary.
    /// Updates both profile and identity state atomically.
    pub fn reactivate_beneficiary(env: Env, admin: Address, beneficiary_id: String, reason: String) {
        admin.require_auth();
        rbac::require_role(&env, &admin, ROLE_ADMIN);
        
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        let mut profile = match beneficiaries.get(beneficiary_id.clone()) {
            Some(p) => p,
            None => panic_with_error!(&env, "Beneficiary not found"),
        };
        
        // Reject if already active
        if profile.is_active {
            panic_with_error!(&env, "Beneficiary already active");
        }
        
        profile.is_active = true;
        profile.last_verified = env.ledger().timestamp();
        
        // Sync reactivation to identity if present
        if let Some(id_hash) = &profile.identity_hash {
            Self::update_identity_active_state(&env, id_hash, true);
        }
        
        beneficiaries.set(beneficiary_id.clone(), profile);
        env.storage().instance().set(&beneficiaries_key, &beneficiaries);
        
        env.events().publish(
            (Symbol::new(&env, "beneficiary"), Symbol::new(&env, "reactivated")),
            (beneficiary_id, admin, reason),
        );
    }

    /// Update trust score in canonical identity (source of truth)
    fn update_identity_trust_score(env: &Env, id_hash: &BytesN<32>, delta: i32) {
        let identities_key = Symbol::new(env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(env));
        
        if let Some(mut identity) = identities.get(id_hash.clone()) {
            if delta > 0 {
                identity.trust_score = (identity.trust_score + delta as u32).min(100);
            } else {
                identity.trust_score = identity.trust_score.saturating_sub((-delta) as u32);
            }
            identity.last_verified = env.ledger().timestamp();
            identities.set(id_hash.clone(), identity);
            env.storage().persistent().set(&identities_key, &identities);
        }
    }

    /// Update wallet address in canonical identity (source of truth)
    fn update_identity_wallet(env: &Env, id_hash: &BytesN<32>, new_wallet: &Address) {
        let identities_key = Symbol::new(env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(env));
        
        if let Some(mut identity) = identities.get(id_hash.clone()) {
            identity.wallet_address = new_wallet.clone();
            identity.last_verified = env.ledger().timestamp();
            identities.set(id_hash.clone(), identity);
            env.storage().persistent().set(&identities_key, &identities);
        }
    }

    /// Update active state in canonical identity (source of truth)
    fn update_identity_active_state(env: &Env, id_hash: &BytesN<32>, is_active: bool) {
        let identities_key = Symbol::new(env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(env));
        
        if let Some(mut identity) = identities.get(id_hash.clone()) {
            identity.is_active = is_active;
            identity.last_verified = env.ledger().timestamp();
            identities.set(id_hash.clone(), identity);
            env.storage().persistent().set(&identities_key, &identities);
        }
    }

    /// Create identity from multiple factors (NO BIOMETRICS)
    /// If a profile with matching wallet_address exists, links them together
    pub fn create_identity_from_factors(
        env: Env,
        registrar: Address,
        factors: Vec<IdentityFactor>,
        recovery_contacts: Vec<Address>,
        camp_location: String,
        wallet_address: Address,
        duress_pin: Option<String>,
    ) -> BytesN<32> {
        registrar.require_auth();
        rbac::require_role(&env, &registrar, ROLE_NGO);
        
        // Require at least 3 factors for security
        if factors.len() < 3 {
            panic!("Minimum 3 identity factors required");
        }
        
        // Generate pseudonymous ID hash from factors
        let id_hash = Self::generate_identity_hash(&env, &factors);
        
        // Check for duplicate identity
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        if identities.contains_key(id_hash.clone()) {
            panic!("Identity already exists");
        }
        
        // Hash duress PIN if provided
        let duress_pin_hash = duress_pin.map(|pin| {
            use soroban_sdk::crypto::sha256;
            sha256(&env, &pin.into())
        });
        
        let identity = BeneficiaryIdentity {
            id_hash: id_hash.clone(),
            creation_factors: factors,
            recovery_contacts,
            trust_score: 50,
            camp_location,
            created_at: env.ledger().timestamp(),
            last_verified: env.ledger().timestamp(),
            wallet_address,
            is_active: true,
            duress_pin_hash,
            geofence_zones: Vec::new(&env),
            temporary_credentials: Vec::new(&env),
            disbursement_ids: Vec::new(&env),
            transfer_ids: Vec::new(&env),
        };
        
        let mut identities = identities;
        identities.set(id_hash.clone(), identity);
        env.storage().persistent().set(&identities_key, &identities);
        
        // Try to link with existing profile by wallet_address
        Self::link_identity_to_profile(&env, &id_hash, &wallet_address);
        
        env.events().publish(
            (Symbol::new(&env, "beneficiary"), Symbol::new(&env, "identity_created")),
            (id_hash.clone(), wallet_address),
        );

        id_hash
    }

    /// Generate pseudonymous identity hash from factors
    fn generate_identity_hash(env: &Env, factors: &Vec<IdentityFactor>) -> BytesN<32> {
        use soroban_sdk::crypto::sha256;
        
        let mut combined = Vec::new(env);
        for factor in factors.iter() {
            combined.push_back(factor.factor_hash.clone());
        }
        
        sha256(env, &combined.to_string().into())
    }

    /// Link an identity to a profile by wallet_address (if exists)
    fn link_identity_to_profile(env: &Env, id_hash: &BytesN<32>, wallet_address: &Address) {
        let beneficiaries_key = Symbol::new(env, "beneficiaries");
        let mut beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(env));
        
        // Find profile with matching wallet_address and no identity_hash yet
        for (bid, mut profile) in beneficiaries.iter() {
            if profile.wallet_address == *wallet_address && profile.identity_hash.is_none() {
                profile.identity_hash = Some(id_hash.clone());
                profile.trust_score = 50; // Sync deprecated field
                beneficiaries.set(bid, profile);
                env.storage().instance().set(&beneficiaries_key, &beneficiaries);
                break;
            }
        }
    }

    /// Social recovery: 3-of-5 trusted contacts can restore access
    pub fn social_recovery(
        env: Env,
        id_hash: BytesN<32>,
        approving_contact: Address,
        new_wallet: Address,
    ) -> bool {
        approving_contact.require_auth();
        crate::rbac::require_role(&env, &approving_contact, crate::rbac::ROLE_RECIPIENT);
        
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let identity = match identities.get(id_hash.clone()) {
            Some(id) => id,
            None => return false,
        };
        
        // Verify approving contact is in recovery list
        let mut is_valid_contact = false;
        for contact in identity.recovery_contacts.iter() {
            if contact == approving_contact {
                is_valid_contact = true;
                break;
            }
        }
        
        if !is_valid_contact {
            return false;
        }
        
        // Get or create recovery request
        let recovery_key = Symbol::new(&env, "recovery_requests");
        let mut recovery_requests: Map<BytesN<32>, SocialRecoveryRequest> = env.storage().instance()
            .get(&recovery_key)
            .unwrap_or(Map::new(&env));
        
        let current_time = env.ledger().timestamp();
        let mut request = recovery_requests.get(id_hash.clone()).unwrap_or(SocialRecoveryRequest {
            beneficiary_id_hash: id_hash.clone(),
            new_wallet: new_wallet.clone(),
            approvals: Vec::new(&env),
            required_approvals: 3, // 3-of-5 threshold
            created_at: current_time,
            expires_at: current_time + 86400, // 24 hours
            is_completed: false,
        });
        
        // Check if request expired
        if current_time > request.expires_at {
            return false;
        }
        
        // Add approval if not already present
        let mut already_approved = false;
        for approval in request.approvals.iter() {
            if approval == approving_contact {
                already_approved = true;
                break;
            }
        }
        
        if !already_approved {
            request.approvals.push_back(approving_contact);
        }
        
        // Check if threshold reached
        if request.approvals.len() >= request.required_approvals {
            // Update identity wallet using helper (source of truth)
            Self::update_identity_wallet(&env, &id_hash, &new_wallet);
            
            request.is_completed = true;
            recovery_requests.set(id_hash, request);
            env.storage().instance().set(&recovery_key, &recovery_requests);
            
            return true;
        }
        
        recovery_requests.set(id_hash, request);
        env.storage().instance().set(&recovery_key, &recovery_requests);
        
        false
    }

    /// Generate temporary credentials for shared devices
    pub fn temporary_credentials(
        env: Env,
        id_hash: BytesN<32>,
        owner: Address,
        device_fingerprint: String,
        duration_seconds: u64,
    ) -> BytesN<32> {
        owner.require_auth();
        crate::rbac::require_role(&env, &owner, crate::rbac::ROLE_RECIPIENT);
        
        let identities_key = Symbol::new(&env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let mut identity = match identities.get(id_hash.clone()) {
            Some(id) => id,
            None => panic!("Identity not found"),
        };
        
        // Verify owner
        if identity.wallet_address != owner {
            panic!("Unauthorized");
        }
        
        // Generate temporary credential
        use soroban_sdk::crypto::sha256;
        let current_time = env.ledger().timestamp();
        let credential_data = format!("{}_{}_{}",
            id_hash.to_string(),
            device_fingerprint,
            current_time
        );
        let credential_hash = sha256(&env, &credential_data.into());
        
        let temp_cred = TemporaryCredential {
            credential_hash: credential_hash.clone(),
            created_at: current_time,
            expires_at: current_time + duration_seconds,
            device_fingerprint,
            is_active: true,
        };
        
        identity.temporary_credentials.push_back(temp_cred);
        identities.set(id_hash, identity);
        env.storage().persistent().set(&identities_key, &identities);
        
        credential_hash
    }

    /// Identity portability: Transfer credentials across camp locations
    pub fn identity_portability(
        env: Env,
        id_hash: BytesN<32>,
        owner: Address,
        new_camp_location: String,
        new_geofence: Option<GeofenceZone>,
    ) {
        owner.require_auth();
        crate::rbac::require_role(&env, &owner, crate::rbac::ROLE_RECIPIENT);
        
        let identities_key = Symbol::new(&env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let mut identity = match identities.get(id_hash.clone()) {
            Some(id) => id,
            None => panic!("Identity not found"),
        };
        
        // Verify owner
        if identity.wallet_address != owner {
            panic!("Unauthorized");
        }
        
        // Update location
        identity.camp_location = new_camp_location;
        identity.last_verified = env.ledger().timestamp();
        
        // Add new geofence zone if provided
        if let Some(zone) = new_geofence {
            identity.geofence_zones.push_back(zone);
        }
        
        identities.set(id_hash, identity);
        env.storage().persistent().set(&identities_key, &identities);
    }

    /// Verify identity with duress mode check
    pub fn verify_identity_with_duress(
        env: Env,
        owner: Address,
        id_hash: BytesN<32>,
        pin: String,
    ) -> (bool, bool) { // (is_valid, is_duress)
        owner.require_auth();
        crate::rbac::require_role(&env, &owner, crate::rbac::ROLE_RECIPIENT);
        use soroban_sdk::crypto::sha256;
        
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let identity = match identities.get(id_hash) {
            Some(id) => id,
            None => return (false, false),
        };
        
        let pin_hash = sha256(&env, &pin.into());
        
        // Check duress PIN first
        if let Some(duress_hash) = identity.duress_pin_hash {
            if pin_hash == duress_hash {
                return (true, true); // Valid but under duress
            }
        }
        
        // Check regular factors (simplified for example)
        // In production, implement proper multi-factor verification
        (true, false)
    }

    /// Check if identity is within a safe geofence zone.
    ///
    /// # Precision and boundary semantics (#122)
    ///
    /// Distance is computed with the shared f64 Haversine implementation in
    /// `crate::geo` (`GeoPoint::distance_to`, WGS84 mean radius 6371 km), not
    /// a coarse integer approximation. Accuracy is metre-level for camp-scale
    /// radii: the residual error of the Haversine model itself (a spherical
    /// approximation of the WGS84 ellipsoid) is well under 0.5% of the
    /// computed distance, and f64 arithmetic keeps rounding error negligible
    /// relative to that. Zone containment is **boundary-inclusive** and
    /// delegated to [`crate::geo::GeofenceZone::contains`], so a point at
    /// exactly `radius_meters` from the centre is inside the zone. Invalid
    /// (non-finite or out-of-range) coordinates fail closed: the check
    /// returns `false` instead of clamping to a fabricated point.
    pub fn check_geofence(
        env: Env,
        id_hash: BytesN<32>,
        current_latitude: f64,
        current_longitude: f64,
    ) -> bool {
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let identity = match identities.get(id_hash) {
            Some(id) => id,
            None => return false,
        };
        
        let current_point = match GeoPoint::new(current_latitude, current_longitude) {
            Ok(point) => point,
            Err(_) => return false,
        };
        
        Self::zone_set_contains_safe(&identity.geofence_zones, &current_point)
    }

    /// Check geofence membership using the legacy scaled-integer coordinate
    /// representation (1e6 microdegrees, `GeoPoint::from_scaled_i64`).
    ///
    /// Kept for migrated callers that still hold scaled coordinates; the
    /// conversion to f64 degrees is lossless to within microdegree rounding
    /// (~0.1 m), so containment results match [`BeneficiaryManager::check_geofence`].
    pub fn check_geofence_scaled(
        env: Env,
        id_hash: BytesN<32>,
        current_lat_scaled: i64,
        current_lng_scaled: i64,
    ) -> bool {
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let identity = match identities.get(id_hash) {
            Some(id) => id,
            None => return false,
        };
        
        let current_point = GeoPoint::from_scaled_i64(current_lat_scaled, current_lng_scaled);
        
        Self::zone_set_contains_safe(&identity.geofence_zones, &current_point)
    }

    /// Containment for a stored zone set: a point is inside when any zone
    /// flagged safe contains it under the shared inclusive-boundary rule.
    fn zone_set_contains_safe(zones: &Vec<GeofenceZone>, point: &GeoPoint) -> bool {
        for zone in zones.iter() {
            if zone.is_safe && zone.contains(point) {
                return true;
            }
        }
        false
    }

    /// Great-circle distance in kilometres between two points given in f64
    /// degrees (#122).
    ///
    /// Replaces the former rough integer approximation used for geofence
    /// safety checks. Implemented with the shared f64 Haversine helper
    /// (`crate::geo::GeoPoint::distance_to`); accuracy is metre-level for
    /// camp-scale distances (see [`BeneficiaryManager::check_geofence`] for
    /// the documented precision limits). Out-of-range or non-finite inputs
    /// fail closed by returning `f64::INFINITY`, which no finite radius can
    /// contain.
    pub fn calculate_distance_km(
        env: Env,
        latitude_a: f64,
        longitude_a: f64,
        latitude_b: f64,
        longitude_b: f64,
    ) -> f64 {
        let point_a = match GeoPoint::new(latitude_a, longitude_a) {
            Ok(point) => point,
            Err(_) => return f64::INFINITY,
        };
        let point_b = match GeoPoint::new(latitude_b, longitude_b) {
            Ok(point) => point,
            Err(_) => return f64::INFINITY,
        };
        point_a.distance_to(&point_b)
    }

    /// Great-circle distance in kilometres for the legacy scaled-integer
    /// coordinate representation (1e6 microdegrees) (#122).
    ///
    /// Inputs are converted with `GeoPoint::from_scaled_i64` and then measured
    /// with the same f64 Haversine path as
    /// [`BeneficiaryManager::calculate_distance_km`], so migrated callers keep
    /// metre-level accuracy without changing their stored formats.
    pub fn calculate_distance_scaled_km(
        env: Env,
        lat_a_scaled: i64,
        lng_a_scaled: i64,
        lat_b_scaled: i64,
        lng_b_scaled: i64,
    ) -> f64 {
        let point_a = GeoPoint::from_scaled_i64(lat_a_scaled, lng_a_scaled);
        let point_b = GeoPoint::from_scaled_i64(lat_b_scaled, lng_b_scaled);
        point_a.distance_to(&point_b)
    }

    /// Boundary-inclusive geofence containment for an ad-hoc centre/radius
    /// pair (#122).
    ///
    /// Returns `true` when the point's Haversine distance from the centre is
    /// less than or equal to `radius_meters` — the exact semantics of
    /// [`crate::geo::GeofenceZone::contains`] — so callers probing zone edges
    /// observe the same inclusive result as stored-zone checks. Invalid
    /// centre or point coordinates fail closed with `false`.
    pub fn geofence_point_within(
        env: Env,
        center_latitude: f64,
        center_longitude: f64,
        radius_meters: u32,
        point_latitude: f64,
        point_longitude: f64,
    ) -> bool {
        let center = match GeoPoint::new(center_latitude, center_longitude) {
            Ok(point) => point,
            Err(_) => return false,
        };
        let point = match GeoPoint::new(point_latitude, point_longitude) {
            Ok(point) => point,
            Err(_) => return false,
        };
        center.distance_to(&point) <= (radius_meters as f64 / 1000.0)
    }

    /// Update trust score based on activity
    pub fn update_trust_score(
        env: Env,
        reviewer: Address,
        id_hash: BytesN<32>,
        activity_type: String,
        is_positive: bool,
    ) {
        reviewer.require_auth();
        crate::rbac::require_any_role(&env, &reviewer, crate::rbac::ROLE_AUDITOR | crate::rbac::ROLE_ADMIN);
        let identities_key = Symbol::new(&env, "identities");
        let mut identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        let mut identity = match identities.get(id_hash.clone()) {
            Some(id) => id,
            None => return,
        };
        
        // Adjust trust score based on activity
        if is_positive {
            identity.trust_score = (identity.trust_score + 5).min(100);
        } else {
            identity.trust_score = identity.trust_score.saturating_sub(10);
        }
        
        identity.last_verified = env.ledger().timestamp();
        identities.set(id_hash, identity);
        env.storage().persistent().set(&identities_key, &identities);
    }

    /// Get identity (returns only non-sensitive data)
    pub fn get_identity(env: Env, id_hash: BytesN<32>) -> Option<BeneficiaryIdentity> {
        let identities_key = Symbol::new(&env, "identities");
        let identities: Map<BytesN<32>, BeneficiaryIdentity> = env.storage().persistent()
            .get(&identities_key)
            .unwrap_or(Map::new(&env));
        
        identities.get(id_hash)
    }

    /// Get complete beneficiary data by beneficiary_id (single source of truth view)
    /// Merges profile (operational) + identity (canonical) for convenience
    pub fn get_beneficiary_complete(env: Env, beneficiary_id: String) -> Option<BeneficiaryComplete> {
        let beneficiaries_key = Symbol::new(&env, "beneficiaries");
        let beneficiaries: Map<String, BeneficiaryProfile> = env.storage().instance()
            .get(&beneficiaries_key)
            .unwrap_or(Map::new(&env));
        
        let profile = beneficiaries.get(beneficiary_id)?;
        
        let identity = if let Some(id_hash) = profile.identity_hash {
            Self::get_identity(env.clone(), id_hash)
        } else {
            None
        };
        
        Some(BeneficiaryComplete {
            profile,
            identity,
        })
    }
}
