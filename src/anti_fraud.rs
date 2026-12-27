use soroban_sdk::{contract, contractimpl, Address, Env, Symbol, String, Vec, Map, U256, u64};
use crate::unique_id::*;

// Performance optimization constants
/// Maximum transactions to scan for velocity check (bounds iteration)
pub const MAX_VELOCITY_SCAN: u32 = 1000;
/// Maximum transactions to scan for amount anomaly check
pub const MAX_AMOUNT_SCAN: u32 = 500;
/// Maximum interaction patterns to check
pub const MAX_PATTERN_SCAN: u32 = 200;
/// Maximum risk profiles to scan for high-risk queries
pub const MAX_RISK_PROFILE_SCAN: u32 = 500;
/// Registration risk threshold above which a registration is flagged for manual review
pub const REGISTRATION_REVIEW_THRESHOLD: u32 = 70;
/// Maximum risk points contributed by the device fingerprint heuristic.
/// Kept strictly below `REGISTRATION_REVIEW_THRESHOLD` so a device signal alone never blocks registration.
pub const DEVICE_RISK_WEIGHT: u32 = 20;
/// Minimum trimmed character length expected for a non-suspicious device fingerprint
pub const MIN_DEVICE_FINGERPRINT_LEN: usize = 10;

/// Derive a severity label from a numeric risk/confidence score (0–100).
/// - 0–29  → "low"
/// - 30–59 → "medium"
/// - 60–79 → "high"
/// - 80+   → "critical"
pub fn severity_from_score(score: u32) -> &'static str {
    match score {
        0..=29  => "low",
        30..=59 => "medium",
        60..=79 => "high",
        _       => "critical",
    }
}

#[contract]
pub struct AntiFraud;

#[derive(Clone)]
pub struct FraudPattern {
    pub id: String,
    pub pattern_type: String, // "duplicate_registration", "suspicious_transactions", "velocity_check"
    pub severity: String, // "low", "medium", "high", "critical"
    pub description: String,
    pub detected_at: u64,
    pub entities_involved: Vec<String>, // beneficiary IDs, merchant IDs, etc.
    pub confidence_score: u32, // 0-100
    pub status: String, // "detected", "investigating", "resolved", "false_positive"
    pub resolution_notes: String,
}

#[derive(Clone)]
pub struct RiskProfile {
    pub entity_id: String,
    pub entity_type: String, // "beneficiary", "merchant", "donor"
    pub risk_score: u32, // 0-100
    pub last_updated: u64,
    pub risk_factors: Vec<RiskFactor>,
    pub flagged_transactions: u32,
    pub total_transactions: u32,
}

#[derive(Clone)]
pub struct RiskFactor {
    pub factor_type: String,
    pub weight: u32,
    pub value: String,
    pub detected_at: u64,
}

#[derive(Clone)]
pub struct SuspiciousTransaction {
    pub id: String,
    pub transaction_hash: String,
    pub beneficiary_id: String,
    pub merchant_id: String,
    pub amount: U256,
    pub timestamp: u64,
    pub risk_score: u32,
    pub alert_reasons: Vec<String>,
    pub status: String, // "flagged", "reviewed", "cleared", "blocked"
    pub reviewer: Option<Address>,
    pub review_notes: String,
}

#[contractimpl]
impl AntiFraud {
    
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

/// Register a new beneficiary with fraud detection
    pub fn register_beneficiary_check(
        env: Env,
        registrar: Address,
        beneficiary_id: String,
        verification_factors: Vec<String>,
        location: String,
        device_fingerprint: String,
    ) -> (bool, String) {
        registrar.require_auth();
        crate::rbac::require_any_role(&env, &registrar, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        crate::rbac::require_any_role(&env, &registrar, crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        // Check for duplicate registrations using various factors
        let risk_score = Self::calculate_registration_risk(&env, &beneficiary_id, &verification_factors, &location, &device_fingerprint);
        
        if risk_score > REGISTRATION_REVIEW_THRESHOLD {
            // High risk - flag for manual review
            Self::create_fraud_alert(
                &env,
                "duplicate_registration",
                &format!("High risk registration detected for beneficiary {}", beneficiary_id),
                vec![beneficiary_id],
                risk_score,
            );
            return (false, String::from_str(&env, "Registration flagged for review"));
        }
        
        // Create risk profile
        let risk_profile = RiskProfile {
            entity_id: beneficiary_id.clone(),
            entity_type: String::from_str(&env, "beneficiary"),
            risk_score,
            last_updated: env.ledger().timestamp(),
            risk_factors: Vec::new(&env),
            flagged_transactions: 0,
            total_transactions: 0,
        };
        
        let profiles_key = Symbol::new(&env, "risk_profiles");
        let mut profiles: Map<String, RiskProfile> = env.storage().instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(&env));
        
        profiles.set(beneficiary_id.clone(), risk_profile);
        env.storage().instance().set(&profiles_key, &profiles);

        // Store beneficiary verification factors for future duplicate similarity checks
        let factors_key = Symbol::new(&env, "beneficiary_factors");
        let mut stored_factors: Map<String, Vec<String>> = env.storage().instance()
            .get(&factors_key)
            .unwrap_or(Map::new(&env));

        stored_factors.set(beneficiary_id, verification_factors);
        env.storage().instance().set(&factors_key, &stored_factors);
        
        (true, String::from_str(&env, "Registration approved"))
    }

    /// Calculate registration risk score (0-100).
    ///
    /// Evaluates verification factor similarity against stored beneficiary profiles,
    /// location heuristic, and device fingerprint risk signal.
    ///
    /// # Limitations
    /// - **Verification factor similarity**: Uses exact string matching (Jaccard similarity)
    ///   over stored beneficiary factor sets, bounded by `MAX_RISK_PROFILE_SCAN`. Does not
    ///   perform fuzzy/phonetic matching, PII normalization, or weighted factor scoring.
    /// - **Location similarity**: Currently an inert placeholder heuristic; coordinate-based
    ///   geospatial proximity is not computed on-chain.
    /// - **Device fingerprint**: Lightweight placeholder heuristic capped at `DEVICE_RISK_WEIGHT`
    ///   so it is never the sole basis for blocking a registration (`REGISTRATION_REVIEW_THRESHOLD`).
    fn calculate_registration_risk(
        env: &Env,
        beneficiary_id: &String,
        verification_factors: &Vec<String>,
        location: &String,
        device_fingerprint: &String,
    ) -> u32 {
        let mut risk_score = 0u32;
        
        // Check for similar verification factors against stored beneficiary profiles
        let profiles_key = Symbol::new(env, "risk_profiles");
        let profiles: Map<String, RiskProfile> = env.storage().instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(env));

        let factors_key = Symbol::new(env, "beneficiary_factors");
        let stored_factors: Map<String, Vec<String>> = env.storage().instance()
            .get(&factors_key)
            .unwrap_or(Map::new(env));

        let beneficiary_type = String::from_str(env, "beneficiary");
        let mut scanned = 0u32;
        
        for (_, existing_profile) in profiles.iter() {
            if scanned >= MAX_RISK_PROFILE_SCAN {
                break; // Bound the scan for performance
            }
            scanned += 1;

            if existing_profile.entity_type == beneficiary_type
                && existing_profile.entity_id != *beneficiary_id
            {
                if let Some(existing_factors) = stored_factors.get(existing_profile.entity_id.clone()) {
                    let similarity = Self::calculate_similarity(verification_factors, &existing_factors);
                    if similarity > 80 {
                        risk_score += 40;
                    } else if similarity >= 50 {
                        risk_score += 20;
                    }
                }
                
                // [INERT / PLACEHOLDER HEURISTIC]: location_similarity returns a static 50 score
                // for any non-empty location; coordinate-based geospatial proximity is not computed.
                if Self::location_similarity(location, &existing_profile.entity_id) > 90 {
                    risk_score += 20;
                }
            }
        }
        
        // Check device fingerprint patterns (placeholder heuristic; never sole basis for blocking)
        if Self::is_suspicious_device(device_fingerprint) {
            risk_score += DEVICE_RISK_WEIGHT;
        }
        
        risk_score.min(100)
    }

    /// Calculate Jaccard similarity percentage (0-100) between two verification factor sets.
    ///
    /// Deduplicates factors within each vector before computing `(|A ∩ B| * 100) / |A ∪ B|`.
    /// Returns `0` if either factor set is empty.
    ///
    /// # Limitations
    /// - Exact string equality only (case-sensitive; no fuzzy, phonetic, or normalized matching).
    /// - All verification factors carry equal weight regardless of identifier strength.
    /// - O(n^2) in the number of factors per profile; intended for small factor lists.
    fn calculate_similarity(factors1: &Vec<String>, factors2: &Vec<String>) -> u32 {
        if factors1.is_empty() || factors2.is_empty() {
            return 0;
        }

        let len1 = factors1.len();
        let len2 = factors2.len();
        let mut unique1 = 0u32;
        let mut intersection = 0u32;

        for i in 0..len1 {
            let f1 = match factors1.get(i) {
                Some(v) => v,
                None => continue,
            };

            // Skip duplicates already seen in factors1
            let mut seen_before = false;
            for prev in 0..i {
                if let Some(prev_val) = factors1.get(prev) {
                    if prev_val == f1 {
                        seen_before = true;
                        break;
                    }
                }
            }
            if seen_before {
                continue;
            }
            unique1 += 1;

            for j in 0..len2 {
                if let Some(f2) = factors2.get(j) {
                    if f1 == f2 {
                        intersection += 1;
                        break;
                    }
                }
            }
        }

        let mut unique2 = 0u32;
        for j in 0..len2 {
            let f2 = match factors2.get(j) {
                Some(v) => v,
                None => continue,
            };

            let mut seen_before = false;
            for prev in 0..j {
                if let Some(prev_val) = factors2.get(prev) {
                    if prev_val == f2 {
                        seen_before = true;
                        break;
                    }
                }
            }
            if !seen_before {
                unique2 += 1;
            }
        }

        let union = unique1 + unique2 - intersection;
        if union == 0 {
            return 0;
        }

        (intersection * 100) / union
    }

    /// [INERT / PLACEHOLDER HEURISTIC]: Location similarity check
    /// Returns fixed placeholder score (50 if location non-empty, else 0); geospatial distance calculation is not implemented.
    fn location_similarity(location1: &str, entity_id: &str) -> u32 {
        // Simple string similarity (in production, use geospatial analysis)
        if location1.len() > 0 {
            50 // Placeholder
        } else {
            0
        }
    }

    /// Lightweight placeholder heuristic to flag potentially suspicious device fingerprints.
    ///
    /// Flags fingerprints that:
    /// 1. Are empty or shorter than `MIN_DEVICE_FINGERPRINT_LEN` (10) characters after trimming.
    /// 2. Exhibit very low character diversity (fewer than 4 distinct characters, e.g. `"000000000000"`).
    /// 3. Contain a standalone automation keyword token (case-insensitive, separated by
    ///    non-alphanumeric boundaries): `bot`, `headless`, `webdriver`, `selenium`,
    ///    `puppeteer`, `phantomjs`, `crawler`, or `scraper`.
    ///
    /// # Limitations (Placeholder Heuristic — Do Not Over-Rely)
    /// - **Not a sole basis for blocking**: Contributes at most `DEVICE_RISK_WEIGHT` points,
    ///   which is strictly below `REGISTRATION_REVIEW_THRESHOLD` (`70`). A suspicious device
    ///   alone cannot block or flag a registration without corroborating risk signals.
    /// - **False negatives (evasion)**: Attackers can trivially bypass this on-chain check by
    ///   supplying any random high-entropy string of 10+ characters without automation tokens.
    /// - **False positives**: Legitimate devices with short IDs, low-diversity serials, or
    ///   identifiers using a reserved token (e.g. `"bot-lab-terminal-01"`) may be flagged,
    ///   though benign substrings such as `"abbott"` or `"robotic"` are avoided via
    ///   token-boundary matching.
    /// - Production deployments should complement this with off-chain device attestation and
    ///   behavioral telemetry.
    fn is_suspicious_device(device_fingerprint: &str) -> bool {
        let trimmed = device_fingerprint.trim();
        if trimmed.len() < MIN_DEVICE_FINGERPRINT_LEN {
            return true;
        }

        // Low-entropy check: flag fingerprints with fewer than 4 distinct bytes
        let mut seen = [0u8; 4];
        let mut distinct_count = 0usize;
        for &b in trimmed.as_bytes() {
            if !seen[..distinct_count].contains(&b) {
                seen[distinct_count] = b;
                distinct_count += 1;
                if distinct_count >= 4 {
                    break;
                }
            }
        }
        if distinct_count < 4 {
            return true;
        }

        // Token-bounded, case-insensitive check for known automation keywords
        const AUTOMATION_TOKENS: [&str; 8] = [
            "bot",
            "headless",
            "webdriver",
            "selenium",
            "puppeteer",
            "phantomjs",
            "crawler",
            "scraper",
        ];

        for token in trimmed.split(|c: char| !c.is_ascii_alphanumeric()) {
            if token.is_empty() {
                continue;
            }
            for &kw in &AUTOMATION_TOKENS {
                if token.eq_ignore_ascii_case(kw) {
                    return true;
                }
            }
        }

        false
    }

    /// Monitor transaction for suspicious patterns
    pub fn monitor_transaction(
        env: Env,
        monitor: Address,
        beneficiary_id: String,
        merchant_id: String,
        amount: U256,
        timestamp: u64,
        transaction_hash: String,
    ) -> (bool, Vec<String>) {
        monitor.require_auth();
        crate::rbac::require_any_role(&env, &monitor, crate::rbac::ROLE_MERCHANT | crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        let mut risk_factors = Vec::new(&env);
        let mut risk_score = 0u32;

        // Record transaction history used by velocity/anomaly checks.
        // This wires the fraud heuristics to real monitor_transaction submissions.
        Self::record_transaction_history(&env, &beneficiary_id, timestamp, amount);
        
        // Velocity check - too many transactions in short time
        if Self::is_velocity_breach(&env, &beneficiary_id, timestamp) {
            risk_factors.push_back(String::from_str(&env, "High transaction velocity"));
            risk_score += 30;
        }
        
        // Amount anomaly - unusually large or small amounts
        if Self::is_amount_anomaly(&env, &beneficiary_id, amount) {
            risk_factors.push_back(String::from_str(&env, "Unusual transaction amount"));
            risk_score += 25;
        }
        
        // Merchant-beneficiary pattern analysis
        if Self::is_suspicious_pattern(&env, &beneficiary_id, &merchant_id) {
            risk_factors.push_back(String::from_str(&env, "Suspicious merchant interaction pattern"));
            risk_score += 35;
        }
        
        // Geographic anomaly
        if Self::is_geographic_anomaly(&env, &beneficiary_id, timestamp) {
            risk_factors.push_back(String::from_str(&env, "Geographic location anomaly"));
            risk_score += 20;
        }
        
        // Update risk profile
        Self::update_risk_profile(&env, &beneficiary_id, risk_score, risk_factors.len() as u32);

        // Record this interaction so is_suspicious_pattern has real data for future checks
        Self::record_interaction_internal(&env, &beneficiary_id, &merchant_id);

        if risk_score > 60 {
            // Create suspicious transaction record
            let suspicious_tx = SuspiciousTransaction {
                id: format!("susp_{}", transaction_hash),
                transaction_hash,
                beneficiary_id: beneficiary_id.clone(),
                merchant_id,
                amount,
                timestamp,
                risk_score,
                alert_reasons: risk_factors.clone(),
                status: String::from_str(&env, "flagged"),
                reviewer: None,
                review_notes: String::from_str(&env, ""),
            };
            
            let suspicious_key = Symbol::new(&env, "suspicious_transactions");
            let mut suspicious: Map<String, SuspiciousTransaction> = env.storage().instance()
                .get(&suspicious_key)
                .unwrap_or(Map::new(&env));
            
            suspicious.set(suspicious_tx.id.clone(), suspicious_tx);
            env.storage().instance().set(&suspicious_key, &suspicious);
            
            return (false, risk_factors);
        }
        
        (true, risk_factors)
    }

    /// Persist per-beneficiary transaction history for fraud heuristics.
    /// History is bounded to MAX_VELOCITY_SCAN most recent entries per beneficiary.
    fn record_transaction_history(env: &Env, beneficiary_id: &String, timestamp: u64, amount: U256) {
        let key = Symbol::new(env, "tx_history_by_beneficiary");
        let mut by_beneficiary: Map<String, Vec<(u64, U256)>> = env
            .storage()
            .instance()
            .get(&key)
            .unwrap_or(Map::new(env));

        let mut history = by_beneficiary
            .get(beneficiary_id.clone())
            .unwrap_or(Vec::new(env));
        history.push_back((timestamp, amount));

        // Keep only the most recent bounded window.
        let len = history.len();
        let mut bounded: Vec<(u64, U256)> = Vec::new(env);
        let start = if len > MAX_VELOCITY_SCAN { len - MAX_VELOCITY_SCAN } else { 0 };
        let mut i = start;
        while i < len {
            if let Some(item) = history.get(i) {
                bounded.push_back(item);
            }
            i += 1;
        }

        by_beneficiary.set(beneficiary_id.clone(), bounded);
        env.storage().instance().set(&key, &by_beneficiary);
    }

    /// Check for velocity breaches (bounded scan for performance).
    ///
    /// Scope: per-beneficiary transaction history (`tx_history_by_beneficiary`),
    /// recorded by `monitor_transaction`. This avoids cross-beneficiary noise and
    /// makes the signal relevant to the entity being evaluated.
    fn is_velocity_breach(env: &Env, beneficiary_id: &String, timestamp: u64) -> bool {
        // Check if more than 10 transactions in last hour for this beneficiary.
        let key = Symbol::new(env, "tx_history_by_beneficiary");
        let by_beneficiary: Map<String, Vec<(u64, U256)>> = env
            .storage()
            .instance()
            .get(&key)
            .unwrap_or(Map::new(env));
        let history: Vec<(u64, U256)> = by_beneficiary.get(beneficiary_id.clone()).unwrap_or(Vec::new(env));

        let mut recent_count = 0u32;
        let mut scanned = 0u32;
        let len = history.len();
        let mut i = 0u32;
        while i < len {
            if scanned >= MAX_VELOCITY_SCAN {
                break; // Bound the scan for performance
            }
            scanned += 1;
            if let Some((tx_timestamp, _)) = history.get(i) {
                if tx_timestamp <= timestamp && timestamp - tx_timestamp < 3600 {
                    recent_count += 1;
                    if recent_count > 10 {
                        return true; // Early exit when threshold exceeded
                    }
                }
            }
            i += 1;
        }

        recent_count > 10
    }

    /// Check for amount anomalies (bounded scan for performance).
    ///
    /// Scope: per-beneficiary transaction history (`tx_history_by_beneficiary`).
    /// This compares a transaction against the beneficiary's own recent average,
    /// not a global platform average.
    ///
    /// Limitations:
    /// - Heuristic only (fixed 3x / 0.1x thresholds), not adaptive statistics.
    /// - Requires prior beneficiary history; first transactions are not flagged.
    /// - Uses bounded recent history and integer arithmetic; extreme outliers or
    ///   very small averages can still produce noisy results.
    /// - Does not normalize by token, category, or purchasing power.
    fn is_amount_anomaly(env: &Env, beneficiary_id: &String, amount: U256) -> bool {
        // Check if amount is significantly different from this beneficiary's average.
        let key = Symbol::new(env, "tx_history_by_beneficiary");
        let by_beneficiary: Map<String, Vec<(u64, U256)>> = env
            .storage()
            .instance()
            .get(&key)
            .unwrap_or(Map::new(env));
        let history: Vec<(u64, U256)> = by_beneficiary.get(beneficiary_id.clone()).unwrap_or(Vec::new(env));

        let mut total_amount = U256::from_u64(0);
        let mut count = 0u32;
        let mut scanned = 0u32;
        let len = history.len();
        let mut i = 0u32;
        while i < len {
            if scanned >= MAX_AMOUNT_SCAN {
                break; // Bound the scan for performance
            }
            scanned += 1;
            if let Some((_, tx_amount)) = history.get(i) {
                total_amount += tx_amount;
                count += 1;
            }
            i += 1;
        }

        if count == 0 {
            return false;
        }

        let average = total_amount / U256::from_u64(count as u64);
        if average == U256::from_u64(0) {
            return false;
        }

        // Flag if amount is more than 3x average or less than 1/10 of average.
        amount > average * 3 || amount < average / 10
    }

    /// Record an interaction between a beneficiary and a merchant.
    /// Populates `interaction_patterns` so `is_suspicious_pattern` has real data to work with.
    pub fn record_interaction(
        env: Env,
        caller: Address,
        beneficiary_id: String,
        merchant_id: String,
    ) {
        caller.require_auth();
        crate::rbac::require_any_role(&env, &caller, crate::rbac::ROLE_MERCHANT | crate::rbac::ROLE_NGO | crate::rbac::ROLE_ADMIN);
        let patterns_key = Symbol::new(&env, "interaction_patterns");
        let mut patterns: Map<String, Map<String, u32>> = env.storage().instance()
            .get(&patterns_key)
            .unwrap_or(Map::new(&env));
        let mut beneficiary_patterns: Map<String, u32> = patterns
            .get(beneficiary_id.clone())
            .unwrap_or(Map::new(&env));
        let current_count: u32 = beneficiary_patterns
            .get(merchant_id.clone())
            .unwrap_or(0);
        beneficiary_patterns.set(merchant_id, current_count + 1);
        patterns.set(beneficiary_id, beneficiary_patterns);
        env.storage().instance().set(&patterns_key, &patterns);
    }

    /// Private helper: record an interaction without auth (called from monitor_transaction internally).
    fn record_interaction_internal(env: &Env, beneficiary_id: &String, merchant_id: &String) {
        let patterns_key = Symbol::new(env, "interaction_patterns");
        let mut patterns: Map<String, Map<String, u32>> = env.storage().instance()
            .get(&patterns_key)
            .unwrap_or(Map::new(env));
        let mut beneficiary_patterns: Map<String, u32> = patterns
            .get(beneficiary_id.clone())
            .unwrap_or(Map::new(env));
        let current_count: u32 = beneficiary_patterns
            .get(merchant_id.clone())
            .unwrap_or(0);
        beneficiary_patterns.set(merchant_id.clone(), current_count + 1);
        patterns.set(beneficiary_id.clone(), beneficiary_patterns);
        env.storage().instance().set(&patterns_key, &patterns);
    }

    /// Check for suspicious merchant interaction patterns (bounded scan for performance)
    fn is_suspicious_pattern(env: &Env, beneficiary_id: &String, merchant_id: &String) -> bool {
        // Check if beneficiary always transacts with same merchant
        let patterns_key = Symbol::new(env, "interaction_patterns");
        let patterns: Map<String, Map<String, u32>> = env.storage().instance()
            .get(&patterns_key)
            .unwrap_or(Map::new(env));
        
        if let Some(beneficiary_patterns) = patterns.get(beneficiary_id) {
            let mut total_interactions = 0;
            let mut merchant_interactions = 0;
            let mut scanned = 0u32;
            
            for (merchant, count) in beneficiary_patterns.iter() {
                if scanned >= MAX_PATTERN_SCAN {
                    break; // Bound the scan for performance
                }
                scanned += 1;
                
                total_interactions += count;
                if merchant == merchant_id {
                    merchant_interactions = count;
                }
            }
            
            if total_interactions > 0 {
                let percentage = (merchant_interactions * 100) / total_interactions;
                return percentage > 80; // More than 80% with same merchant
            }
        }
        
        false
    }

    /// [INERT / PLACEHOLDER HEURISTIC]: Check for geographic anomalies
    /// Returns false unconditionally because transaction GPS/location telemetry is not currently captured on-chain.
    fn is_geographic_anomaly(env: &Env, beneficiary_id: &String, timestamp: u64) -> bool {
        // Check if transactions are happening in impossible locations
        // This would require location data from transactions
        false // Placeholder
    }

    /// Update risk profile
    fn update_risk_profile(env: &Env, beneficiary_id: &String, risk_score: u32, flagged_count: u32) {
        let profiles_key = Symbol::new(env, "risk_profiles");
        let mut profiles: Map<String, RiskProfile> = env.storage().instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(env));
        
        if let Some(mut profile) = profiles.get(beneficiary_id) {
            profile.risk_score = (profile.risk_score + risk_score) / 2; // Average with previous
            profile.last_updated = env.ledger().timestamp();
            profile.flagged_transactions += flagged_count;
            profiles.set(beneficiary_id, profile);
            env.storage().instance().set(&profiles_key, &profiles);
        }
    }

    /// Create fraud alert (severity is derived from confidence_score)
    fn create_fraud_alert(
        env: &Env,
        pattern_type: &str,
        description: &str,
        entities: Vec<String>,
        confidence_score: u32,
    ) {
        let severity = severity_from_score(confidence_score);
        // Use first entity for alert ID, or pattern_type if no entities
        let entity_id = entities.get(0).unwrap_or(String::from_str(env, "unknown"));
        let alert_id = generate_fraud_alert_id(env, &entity_id, pattern_type);
        let alert = FraudPattern {
            id: alert_id,
            pattern_type: String::from_str(env, pattern_type),
            severity: String::from_str(env, severity),
            description: String::from_str(env, description),
            detected_at: env.ledger().timestamp(),
            entities_involved: entities,
            confidence_score,
            status: String::from_str(env, "detected"),
            resolution_notes: String::from_str(env, ""),
        };
        
        let alerts_key = Symbol::new(env, "fraud_alerts");
        let mut alerts: Map<String, FraudPattern> = env.storage().instance()
            .get(&alerts_key)
            .unwrap_or(Map::new(env));
        
        alerts.set(alert.id.clone(), alert);
        env.storage().instance().set(&alerts_key, &alerts);
    }

    /// Get risk profile for entity
    pub fn get_risk_profile(env: Env, entity_id: String) -> Option<RiskProfile> {
        let profiles_key = Symbol::new(&env, "risk_profiles");
        let profiles: Map<String, RiskProfile> = env.storage().instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(&env));
        
        profiles.get(entity_id)
    }

    /// Get fraud alerts, scoped to an optional domain prefix.
    ///
    /// Requires `ROLE_AUDITOR | ROLE_ADMIN`. If `domain` is non-empty, only returns
    /// alerts where at least one entry in `entities_involved` starts with the domain prefix.
    /// An empty `domain` returns all alerts (admin convenience).
    pub fn get_fraud_alerts(env: Env, caller: Address, domain: String) -> Vec<FraudPattern> {
        caller.require_auth();
        crate::rbac::require_any_role(&env, &caller, crate::rbac::ROLE_AUDITOR | crate::rbac::ROLE_ADMIN);

        let alerts_key = Symbol::new(&env, "fraud_alerts");
        let alerts: Map<String, FraudPattern> = env.storage().instance()
            .get(&alerts_key)
            .unwrap_or(Map::new(&env));

        let domain_str = domain.to_string();
        let filter_by_domain = !domain_str.is_empty();

        let mut result = Vec::new(&env);
        for (_, alert) in alerts.iter() {
            if filter_by_domain {
                let mut matched = false;
                for entity in alert.entities_involved.iter() {
                    if entity.to_string().starts_with(domain_str.as_str()) {
                        matched = true;
                        break;
                    }
                }
                if matched {
                    result.push_back(alert);
                }
            } else {
                result.push_back(alert);
            }
        }
        result
    }

    /// Review suspicious transaction
    pub fn review_transaction(
        env: Env,
        reviewer: Address,
        transaction_id: String,
        status: String, // "cleared", "blocked"
        notes: String,
    ) {
        reviewer.require_auth();
        crate::rbac::require_any_role(&env, &reviewer, crate::rbac::ROLE_AUDITOR | crate::rbac::ROLE_ADMIN);

        let suspicious_key = Symbol::new(&env, "suspicious_transactions");
        let mut suspicious: Map<String, SuspiciousTransaction> = env.storage().instance()
            .get(&suspicious_key)
            .unwrap_or(Map::new(&env));

        if let Some(mut transaction) = suspicious.get(transaction_id.clone()) {
            // High-severity transactions require ROLE_ADMIN to review
            if transaction.risk_score >= 70 {
                crate::rbac::require_role(&env, &reviewer, crate::rbac::ROLE_ADMIN);
            }
            transaction.status = status.clone();
            transaction.reviewer = Some(reviewer.clone());
            transaction.review_notes = notes;
            suspicious.set(transaction_id.clone(), transaction);
            env.storage().instance().set(&suspicious_key, &suspicious);
        }

        // Emit audit trail event
        env.events().publish(
            (Symbol::new(&env, "review_audit"), reviewer.clone()),
            (transaction_id.clone(), status.clone(), env.ledger().timestamp()),
        );
    }

    /// Get high-risk entities (bounded scan for performance)
    ///
    /// Restricted to authorized contexts (auditor or admin) to avoid exposing
    /// sensitive risk data to unprivileged callers (#155). Intended audience:
    /// auditors and platform admins reviewing risk profiles.
    pub fn get_high_risk_entities(env: Env, caller: Address, threshold: u32) -> Vec<RiskProfile> {
        caller.require_auth();
        crate::rbac::require_any_role(&env, &caller, crate::rbac::ROLE_AUDITOR | crate::rbac::ROLE_ADMIN);

        let profiles_key = Symbol::new(&env, "risk_profiles");
        let profiles: Map<String, RiskProfile> = env.storage().instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(&env));
        
        let mut high_risk = Vec::new(&env);
        let mut scanned = 0u32;
        
        for (_, profile) in profiles.iter() {
            if scanned >= MAX_RISK_PROFILE_SCAN {
                break; // Bound the scan for performance
            }
            scanned += 1;
            
            if profile.risk_score >= threshold {
                high_risk.push_back(profile);
            }
        }
        high_risk
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{Env, Map, String, Symbol, Vec};

    fn make_factors(env: &Env, items: &[&str]) -> Vec<String> {
        let mut v = Vec::new(env);
        for item in items {
            v.push_back(String::from_str(env, item));
        }
        v
    }

    fn seed_beneficiary_profile(env: &Env, id: &str, factors: &[&str]) {
        let entity_id = String::from_str(env, id);
        let profile = RiskProfile {
            entity_id: entity_id.clone(),
            entity_type: String::from_str(env, "beneficiary"),
            risk_score: 0,
            last_updated: 0,
            risk_factors: Vec::new(env),
            flagged_transactions: 0,
            total_transactions: 0,
        };

        let profiles_key = Symbol::new(env, "risk_profiles");
        let mut profiles: Map<String, RiskProfile> = env
            .storage()
            .instance()
            .get(&profiles_key)
            .unwrap_or(Map::new(env));
        profiles.set(entity_id.clone(), profile);
        env.storage().instance().set(&profiles_key, &profiles);

        let factors_key = Symbol::new(env, "beneficiary_factors");
        let mut stored_factors: Map<String, Vec<String>> = env
            .storage()
            .instance()
            .get(&factors_key)
            .unwrap_or(Map::new(env));
        stored_factors.set(entity_id, make_factors(env, factors));
        env.storage().instance().set(&factors_key, &stored_factors);
    }

    #[test]
    fn test_calculate_similarity_detects_overlaps() {
        let env = Env::default();

        let f1 = make_factors(&env, &["nid:12345", "phone:555-0100", "dob:1990-01-01"]);
        let f_exact = make_factors(&env, &["nid:12345", "phone:555-0100", "dob:1990-01-01"]);
        let f_partial = make_factors(&env, &["nid:12345", "phone:555-0100", "dob:1985-05-05"]);
        let f_disjoint = make_factors(&env, &["nid:99999", "phone:555-9999", "dob:2000-12-31"]);
        let f_empty = make_factors(&env, &[]);
        let f_dups = make_factors(&env, &["nid:12345", "nid:12345"]);

        assert_eq!(AntiFraud::calculate_similarity(&f1, &f_exact), 100);
        assert_eq!(AntiFraud::calculate_similarity(&f1, &f_partial), 50);
        assert_eq!(AntiFraud::calculate_similarity(&f1, &f_disjoint), 0);
        assert_eq!(AntiFraud::calculate_similarity(&f1, &f_empty), 0);
        assert_eq!(AntiFraud::calculate_similarity(&f_empty, &f1), 0);
        // Deduplication prevents duplicate entries from inflating similarity
        assert_eq!(AntiFraud::calculate_similarity(&f_dups, &f1), 33);
    }

    #[test]
    fn test_registration_risk_detects_similarity_against_stored_profiles() {
        let env = Env::default();
        let contract_id = env.register_contract(None, AntiFraud);

        env.as_contract(&contract_id, || {
            seed_beneficiary_profile(
                &env,
                "ben_existing_1",
                &["nid:12345", "phone:555-0100", "dob:1990-01-01"],
            );

            let location = String::from_str(&env, "sector-7");
            let clean_device = String::from_str(&env, "android-pixel8-fp98765");

            // Exact overlap with stored profile produces non-zero risk (>80% similarity -> +40)
            let dup_factors = make_factors(&env, &["nid:12345", "phone:555-0100", "dob:1990-01-01"]);
            let dup_risk = AntiFraud::calculate_registration_risk(
                &env,
                &String::from_str(&env, "ben_new_dup"),
                &dup_factors,
                &location,
                &clean_device,
            );
            assert!(dup_risk >= 40, "expected non-zero duplicate risk, got {}", dup_risk);

            // Partial overlap (50%) produces moderate risk (+20)
            let partial_factors = make_factors(&env, &["nid:12345", "phone:555-0100", "dob:1985-05-05"]);
            let partial_risk = AntiFraud::calculate_registration_risk(
                &env,
                &String::from_str(&env, "ben_new_partial"),
                &partial_factors,
                &location,
                &clean_device,
            );
            assert_eq!(partial_risk, 20);

            // Disjoint profile with clean device produces 0 risk
            let distinct_factors = make_factors(&env, &["nid:99999", "phone:555-9999", "dob:2000-12-31"]);
            let distinct_risk = AntiFraud::calculate_registration_risk(
                &env,
                &String::from_str(&env, "ben_new_clean"),
                &distinct_factors,
                &location,
                &clean_device,
            );
            assert_eq!(distinct_risk, 0);

            // Re-checking the same beneficiary_id does not self-match
            let self_risk = AntiFraud::calculate_registration_risk(
                &env,
                &String::from_str(&env, "ben_existing_1"),
                &dup_factors,
                &location,
                &clean_device,
            );
            assert_eq!(self_risk, 0);
        });
    }

    #[test]
    fn test_is_suspicious_device_false_positives_and_negatives() {
        // Legitimate fingerprints, including words containing "bot" as a substring (no false positive)
        assert!(!AntiFraud::is_suspicious_device("android-pixel8-fp98765"));
        assert!(!AntiFraud::is_suspicious_device("abbott-tablet-98765"));
        assert!(!AntiFraud::is_suspicious_device("robotic-aid-device-01"));

        // True positives: short, low-entropy padding, and automation keyword tokens
        assert!(AntiFraud::is_suspicious_device("short"));
        assert!(AntiFraud::is_suspicious_device("000000000000"));
        assert!(AntiFraud::is_suspicious_device("abababababab"));
        assert!(AntiFraud::is_suspicious_device("BOT-client-12345"));
        assert!(AntiFraud::is_suspicious_device("headless-chrome-123"));
        assert!(AntiFraud::is_suspicious_device("selenium_driver_01"));

        // Documented false negative: high-entropy spoofed string evades on-chain heuristic
        assert!(!AntiFraud::is_suspicious_device("x9k2m7p4q1w8z3"));

        // Documented false positive: legitimate device using a reserved token or short serial
        assert!(AntiFraud::is_suspicious_device("bot-lab-terminal-01"));
        assert!(AntiFraud::is_suspicious_device("dev-12345"));
    }

    #[test]
    fn test_suspicious_device_is_not_sole_basis_for_blocking() {
        let env = Env::default();
        let contract_id = env.register_contract(None, AntiFraud);

        env.as_contract(&contract_id, || {
            let factors = make_factors(&env, &["nid:54321", "phone:555-0199"]);
            let location = String::from_str(&env, "sector-2");
            let suspicious_device = String::from_str(&env, "headless-chrome-123");

            let risk = AntiFraud::calculate_registration_risk(
                &env,
                &String::from_str(&env, "ben_suspicious_dev_only"),
                &factors,
                &location,
                &suspicious_device,
            );

            assert_eq!(risk, DEVICE_RISK_WEIGHT);
            assert!(
                risk <= REGISTRATION_REVIEW_THRESHOLD,
                "device heuristic alone must not exceed registration review threshold"
            );
        });
    }
}
