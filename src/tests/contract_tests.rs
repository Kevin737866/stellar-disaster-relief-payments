#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, String, Vec,
};

use crate::rbac::{self, ROLE_ADMIN, ROLE_AUDITOR, ROLE_NGO, ROLE_OPERATOR, ROLE_RECIPIENT};

// ── BeneficiaryManager ───────────────────────────────────────────────────────

mod beneficiary_tests {
    use super::*;
    use crate::{BeneficiaryManager, beneficiary_manager::VerificationFactor};

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        rbac::seed_initial_roles(&env, &admin, &ngo, &admin, &admin);
        (env, admin, ngo)
    }

    fn make_factors(env: &Env) -> Vec<VerificationFactor> {
        let mut v = Vec::new(env);
        v.push_back(VerificationFactor {
            factor_type: String::from_str(env, "possession"),
            value: String::from_str(env, "doc_hash_abc"),
            weight: 40,
            verified_at: env.ledger().timestamp(),
        });
        v
    }

    #[test]
    fn test_ngo_can_register_beneficiary() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        client.register_beneficiary(
            &ngo,
            &String::from_str(&env, "b1"),
            &String::from_str(&env, "Alice"),
            &String::from_str(&env, "disaster1"),
            &String::from_str(&env, "camp_a"),
            &Address::generate(&env),
            &4,
            &Vec::new(&env),
            &make_factors(&env),
        );
        assert!(client.get_beneficiary(&String::from_str(&env, "b1")).is_some());
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_ngo_cannot_register_beneficiary() {
        let (env, admin, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        client.register_beneficiary(
            &admin, // admin has ROLE_ADMIN, not ROLE_NGO
            &String::from_str(&env, "b2"),
            &String::from_str(&env, "Bob"),
            &String::from_str(&env, "disaster1"),
            &String::from_str(&env, "camp_b"),
            &Address::generate(&env),
            &1,
            &Vec::new(&env),
            &make_factors(&env),
        );
    }

    #[test]
    fn test_admin_can_deactivate_beneficiary() {
        let (env, admin, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        client.register_beneficiary(
            &ngo,
            &String::from_str(&env, "b3"),
            &String::from_str(&env, "Carol"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_c"),
            &Address::generate(&env),
            &2,
            &Vec::new(&env),
            &make_factors(&env),
        );
        client.deactivate_beneficiary(&admin, &String::from_str(&env, "b3"));
        let profile = client.get_beneficiary(&String::from_str(&env, "b3")).unwrap();
        assert!(!profile.is_active);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_ngo_cannot_deactivate_beneficiary() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        client.register_beneficiary(
            &ngo,
            &String::from_str(&env, "b4"),
            &String::from_str(&env, "Dave"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_d"),
            &Address::generate(&env),
            &1,
            &Vec::new(&env),
            &make_factors(&env),
        );
        client.deactivate_beneficiary(&ngo, &String::from_str(&env, "b4"));
    }

    #[test]
    fn test_admin_can_reactivate_inactive_beneficiary() {
        let (env, admin, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        let ben_id = String::from_str(&env, "b_reactivate");
        
        // Register and deactivate
        client.register_beneficiary(
            &ngo,
            &ben_id,
            &String::from_str(&env, "Emma"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_e"),
            &Address::generate(&env),
            &2,
            &Vec::new(&env),
            &make_factors(&env),
        );
        
        client.deactivate_beneficiary(&admin, &ben_id);
        let inactive = client.get_beneficiary(&ben_id).unwrap();
        assert!(!inactive.is_active);
        
        // Reactivate
        client.reactivate_beneficiary(&admin, &ben_id, &String::from_str(&env, "Medical clearance received"));
        let reactivated = client.get_beneficiary(&ben_id).unwrap();
        assert!(reactivated.is_active);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_ngo_cannot_reactivate_beneficiary() {
        let (env, admin, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        let ben_id = String::from_str(&env, "b_reactivate_ngo");
        
        client.register_beneficiary(
            &ngo,
            &ben_id,
            &String::from_str(&env, "Frank"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_f"),
            &Address::generate(&env),
            &1,
            &Vec::new(&env),
            &make_factors(&env),
        );
        
        client.deactivate_beneficiary(&admin, &ben_id);
        client.reactivate_beneficiary(&ngo, &ben_id, &String::from_str(&env, "NGO trying to reactivate"));
    }

    #[test]
    #[should_panic(expected = "Beneficiary already active")]
    fn test_cannot_reactivate_already_active_beneficiary() {
        let (env, admin, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        let ben_id = String::from_str(&env, "b_already_active");
        
        client.register_beneficiary(
            &ngo,
            &ben_id,
            &String::from_str(&env, "Grace"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_g"),
            &Address::generate(&env),
            &2,
            &Vec::new(&env),
            &make_factors(&env),
        );
        
        // Try to reactivate without deactivating first
        client.reactivate_beneficiary(&admin, &ben_id, &String::from_str(&env, "Invalid reactivation"));
    }

    #[test]
    #[should_panic(expected = "Beneficiary not found")]
    fn test_cannot_reactivate_unknown_beneficiary() {
        let (env, admin, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        
        client.reactivate_beneficiary(&admin, &String::from_str(&env, "unknown_ben"), &String::from_str(&env, "attempt"));
    }

    #[test]
    fn test_identity_synced_on_reactivation() {
        let (env, admin, ngo) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        let ben_id = String::from_str(&env, "b_identity_sync");
        
        // Register beneficiary (creates both profile and identity)
        client.register_beneficiary(
            &ngo,
            &ben_id,
            &String::from_str(&env, "Henry"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_h"),
            &Address::generate(&env),
            &2,
            &Vec::new(&env),
            &make_factors(&env),
        );
        
        // Deactivate (should sync to identity)
        client.deactivate_beneficiary(&admin, &ben_id);
        let inactive = client.get_beneficiary(&ben_id).unwrap();
        assert!(!inactive.is_active);
        
        // Reactivate (should sync to identity)
        client.reactivate_beneficiary(&admin, &ben_id, &String::from_str(&env, "Re-eligible"));
        let reactivated = client.get_beneficiary(&ben_id).unwrap();
        assert!(reactivated.is_active);
    }

    #[test]
    fn test_owner_can_update_location() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        client.register_beneficiary(
            &ngo,
            &String::from_str(&env, "b5"),
            &String::from_str(&env, "Eve"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_e"),
            &wallet,
            &1,
            &Vec::new(&env),
            &make_factors(&env),
        );
        // Default policy (#123): self-service update allowed within the rate
        // limit, no corroboration required.
        client.update_location(
            &wallet,
            &String::from_str(&env, "b5"),
            &String::from_str(&env, "camp_f"),
            &None,
        );
        let profile = client.get_beneficiary(&String::from_str(&env, "b5")).unwrap();
        assert_eq!(profile.location, String::from_str(&env, "camp_f"));
    }

    #[test]
    #[should_panic(expected = "Unauthorized: caller is not the beneficiary")]
    fn test_non_owner_cannot_update_location() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        let impostor = Address::generate(&env);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        rbac::assign_role(&env, &admin, &impostor, ROLE_RECIPIENT);
        client.register_beneficiary(
            &ngo,
            &String::from_str(&env, "b6"),
            &String::from_str(&env, "Frank"),
            &String::from_str(&env, "d1"),
            &String::from_str(&env, "camp_g"),
            &wallet,
            &1,
            &Vec::new(&env),
            &make_factors(&env),
        );
        client.update_location(
            &impostor,
            &String::from_str(&env, "b6"),
            &String::from_str(&env, "camp_h"),
            &None,
        );
    }

    // ── #123: location-change event log, rate limit, corroboration policy ──

    fn register_with_wallet(
        env: &Env,
        client: &crate::BeneficiaryManagerClient,
        ngo: &Address,
        beneficiary_id: &str,
        wallet: &Address,
    ) -> Vec<String> {
        client.register_beneficiary(
            ngo,
            &String::from_str(env, beneficiary_id),
            &String::from_str(env, "Family unit"),
            &String::from_str(env, "d1"),
            &String::from_str(env, "camp_initial"),
            wallet,
            &1,
            &Vec::new(env),
            &make_factors(env),
        )
    }

    #[test]
    fn test_update_location_emits_event_and_records_new_location() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_event", &wallet);

        let events_before = env.events().all().len();

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_event"),
            &String::from_str(&env, "camp_new"),
            &None,
        );

        // The change is observable: exactly one new event was published and
        // the stored profile carries the new location.
        assert_eq!(env.events().all().len(), events_before + 1);

        let profile = client.get_beneficiary(&String::from_str(&env, "b_event")).unwrap();
        assert_eq!(profile.location, String::from_str(&env, "camp_new"));
    }

    #[test]
    #[should_panic(expected = "Location update rate limit exceeded")]
    fn test_update_location_is_rate_limited_within_the_interval() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_rate", &wallet);

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_rate"),
            &String::from_str(&env, "camp_second"),
            &None,
        );
        // Same ledger timestamp: still inside the default 24h window.
        client.update_location(
            &wallet,
            &String::from_str(&env, "b_rate"),
            &String::from_str(&env, "camp_third"),
            &None,
        );
    }

    #[test]
    fn test_update_location_allowed_again_after_rate_limit_window() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_rate_ok", &wallet);

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_rate_ok"),
            &String::from_str(&env, "camp_second"),
            &None,
        );

        let min_interval = client.get_location_policy().1;
        env.ledger().with_mut(|l| {
            l.timestamp += min_interval + 1;
        });

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_rate_ok"),
            &String::from_str(&env, "camp_third"),
            &None,
        );
        let profile = client.get_beneficiary(&String::from_str(&env, "b_rate_ok")).unwrap();
        assert_eq!(profile.location, String::from_str(&env, "camp_third"));
    }

    #[test]
    #[should_panic(expected = "Location update requires NGO corroboration")]
    fn test_policy_enabled_location_update_requires_corroboration() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_policy", &wallet);

        // Enable the corroboration policy, then attempt an uncorroborated
        // self-service change.
        client.set_location_corroboration_required(&admin, &true);
        let (required, _) = client.get_location_policy();
        assert!(required);

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_policy"),
            &String::from_str(&env, "camp_uncorroborated"),
            &None,
        );
    }

    #[test]
    fn test_policy_enabled_location_update_accepts_ngo_corroborated_change() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_corroborated", &wallet);

        client.set_location_corroboration_required(&admin, &true);

        client.update_location(
            &wallet,
            &String::from_str(&env, "b_corroborated"),
            &String::from_str(&env, "camp_corroborated"),
            &Some(ngo.clone()),
        );

        let profile = client.get_beneficiary(&String::from_str(&env, "b_corroborated")).unwrap();
        assert_eq!(profile.location, String::from_str(&env, "camp_corroborated"));
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_policy_enabled_location_update_rejects_non_ngo_corroborator() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        rbac::assign_role(&env, &admin, &wallet, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);
        register_with_wallet(&env, &client, &ngo, "b_bad_corr", &wallet);

        client.set_location_corroboration_required(&admin, &true);

        // Admin holds ROLE_ADMIN but not ROLE_NGO, so it cannot corroborate.
        client.update_location(
            &wallet,
            &String::from_str(&env, "b_bad_corr"),
            &String::from_str(&env, "camp_bad_corr"),
            &Some(admin.clone()),
        );
    }

    // ── #124: salted recovery-code derivation ──────────────────────────────

    #[test]
    fn test_register_returns_three_distinct_salted_recovery_codes() {
        let (env, admin, ngo) = setup();
        let wallet = Address::generate(&env);
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);

        let codes_a = register_with_wallet(&env, &client, &ngo, "b_codes_a", &wallet);
        let codes_b = register_with_wallet(&env, &client, &ngo, "b_codes_b", &wallet);

        assert_eq!(codes_a.len(), 3);
        assert_ne!(codes_a.get(0).unwrap(), codes_a.get(1).unwrap());
        assert_ne!(codes_a.get(1).unwrap(), codes_a.get(2).unwrap());
        assert_ne!(codes_a.get(0).unwrap(), codes_a.get(2).unwrap());

        // Codes differ across beneficiaries for the same index.
        assert_ne!(codes_a.get(0).unwrap(), codes_b.get(0).unwrap());
        assert_ne!(codes_a.get(2).unwrap(), codes_b.get(2).unwrap());
    }

    #[test]
    fn test_recovery_code_derivation_is_salt_dependent() {
        let (env, _, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);

        let beneficiary = String::from_str(&env, "b_derive");
        let other_beneficiary = String::from_str(&env, "b_derive_other");
        let salt_a = String::from_str(&env, "rcv_salt_1_1");
        let salt_b = String::from_str(&env, "rcv_salt_2_1");

        let base = client.recovery_code_hash(&salt_a, &beneficiary, &0u32);

        // Same beneficiary and index, different salt: different hash.
        let different_salt = client.recovery_code_hash(&salt_b, &beneficiary, &0u32);
        assert_ne!(base, different_salt);

        // Same salt and index, different beneficiary: different hash.
        let different_beneficiary = client.recovery_code_hash(&salt_a, &other_beneficiary, &0u32);
        assert_ne!(base, different_beneficiary);

        // Same salt, beneficiary, and index: deterministic and equal.
        let repeated = client.recovery_code_hash(&salt_a, &beneficiary, &0u32);
        assert_eq!(base, repeated);

        // Index still participates in the preimage.
        let next_index = client.recovery_code_hash(&salt_a, &beneficiary, &1u32);
        assert_ne!(base, next_index);
    }

    // ── #122: accurate geofence distance and inclusive boundary ────────────

    #[test]
    fn test_geofence_distance_matches_haversine_reference() {
        let (env, _, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);

        // Port-au-Prince to Cap-Haïtien is ~130 km; the accurate f64
        // Haversine path must land inside a tight tolerance.
        let distance = client.calculate_distance_km(
            &18.5944,
            &-72.3074,
            &19.7589,
            &-72.2028,
        );
        assert!((distance - 130.0).abs() < 5.0);

        // Coincident points are at zero distance.
        let zero = client.calculate_distance_km(&18.5944, &-72.3074, &18.5944, &-72.3074);
        assert!(zero.abs() < 1e-9);
    }

    #[test]
    fn test_geofence_distance_scaled_path_matches_degree_path() {
        let (env, _, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);

        // Same pair of points expressed as 1e6 microdegrees (legacy format).
        let degrees = client.calculate_distance_km(
            &18.5944,
            &-72.3074,
            &19.7589,
            &-72.2028,
        );
        let scaled = client.calculate_distance_scaled_km(
            &18_594_400i64,
            &-72_307_400i64,
            &19_758_900i64,
            &-72_202_800i64,
        );
        assert!((degrees - scaled).abs() < 0.05);
    }

    #[test]
    fn test_geofence_boundary_is_inclusive_and_edges_are_classified() {
        let (env, _, _) = setup();
        let contract_id = env.register_contract(None, BeneficiaryManager);
        let client = crate::BeneficiaryManagerClient::new(&env, &contract_id);

        // 1 km radius around the origin on the equator; one degree of
        // longitude there is ~111 km.
        let center_lat = 0.0f64;
        let center_lng = 0.0f64;
        let radius_meters = 1000u32;

        // Exactly on the boundary (distance ~= radius): included.
        let on_boundary_lng = 1.0f64 / 111.0f64;
        assert!(client.geofence_point_within(
            &center_lat,
            &center_lng,
            &radius_meters,
            &0.0f64,
            &on_boundary_lng,
        ));

        // Just inside the radius: included.
        let just_inside_lng = 0.99f64 / 111.0f64;
        assert!(client.geofence_point_within(
            &center_lat,
            &center_lng,
            &radius_meters,
            &0.0f64,
            &just_inside_lng,
        ));

        // Just outside the radius: excluded.
        let just_outside_lng = 1.01f64 / 111.0f64;
        assert!(!client.geofence_point_within(
            &center_lat,
            &center_lng,
            &radius_meters,
            &0.0f64,
            &just_outside_lng,
        ));

        // Invalid probe coordinates fail closed rather than misclassifying.
        assert!(!client.geofence_point_within(
            &center_lat,
            &center_lng,
            &radius_meters,
            &91.0f64,
            &0.0f64,
        ));
    }
}

// ── CashTransfer ─────────────────────────────────────────────────────────────

mod cash_transfer_tests {
    use super::*;
    use crate::{CashTransfer, cash_transfer::SpendingRule};
    use soroban_sdk::{Map, U256};

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        rbac::seed_initial_roles(&env, &admin, &ngo, &admin, &admin);
        (env, admin, ngo)
    }

    #[test]
    fn test_ngo_can_create_transfer() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, CashTransfer);
        let client = crate::CashTransferClient::new(&env, &contract_id);
        client.create_transfer(
            &ngo,
            &String::from_str(&env, "t1"),
            &String::from_str(&env, "b1"),
            &U256::from_u64(&env, 500),
            &String::from_str(&env, "USDC"),
            &(env.ledger().timestamp() + 86400),
            &Vec::new(&env),
            &String::from_str(&env, "food aid"),
        );
        assert!(client.get_transfer(&String::from_str(&env, "t1")).is_some());
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_ngo_cannot_create_transfer() {
        let (env, admin, _) = setup();
        let contract_id = env.register_contract(None, CashTransfer);
        let client = crate::CashTransferClient::new(&env, &contract_id);
        client.create_transfer(
            &admin,
            &String::from_str(&env, "t2"),
            &String::from_str(&env, "b2"),
            &U256::from_u64(&env, 100),
            &String::from_str(&env, "USDC"),
            &(env.ledger().timestamp() + 86400),
            &Vec::new(&env),
            &String::from_str(&env, "test"),
        );
    }

    #[test]
    fn test_operator_can_cleanup_expired_transfers() {
        let (env, admin, _) = setup();
        let operator = Address::generate(&env);
        rbac::assign_role(&env, &admin, &operator, ROLE_OPERATOR);
        let contract_id = env.register_contract(None, CashTransfer);
        let client = crate::CashTransferClient::new(&env, &contract_id);
        client.cleanup_expired_transfers(&operator); // must not panic
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_operator_cannot_cleanup_expired_transfers() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, CashTransfer);
        let client = crate::CashTransferClient::new(&env, &contract_id);
        client.cleanup_expired_transfers(&ngo);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: caller is not the transfer creator")]
    fn test_non_creator_cannot_recall_funds() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, CashTransfer);
        let client = crate::CashTransferClient::new(&env, &contract_id);
        client.create_transfer(
            &ngo,
            &String::from_str(&env, "t3"),
            &String::from_str(&env, "b3"),
            &U256::from_u64(&env, 100),
            &String::from_str(&env, "USDC"),
            &(env.ledger().timestamp() - 1), // already expired
            &Vec::new(&env),
            &String::from_str(&env, "test"),
        );
        let impostor = Address::generate(&env);
        client.recall_funds(&impostor, &String::from_str(&env, "t3"));
    }
}

// ── MerchantNetwork ──────────────────────────────────────────────────────────

mod merchant_tests {
    use super::*;
    use crate::{MerchantNetwork, merchant_network::Location};

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        rbac::seed_initial_roles(&env, &admin, &ngo, &admin, &admin);
        (env, admin, ngo)
    }

    fn make_location(env: &Env) -> Location {
        Location {
            latitude: 10.0,
            longitude: 20.0,
            address: String::from_str(env, "123 Main St"),
            city: String::from_str(env, "City"),
            country: String::from_str(env, "Country"),
            postal_code: String::from_str(env, "00000"),
        }
    }

    #[test]
    fn test_anyone_can_register_merchant() {
        let (env, _, _) = setup();
        let owner = Address::generate(&env);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.register_merchant(
            &owner,
            &String::from_str(&env, "m1"),
            &String::from_str(&env, "Shop A"),
            &String::from_str(&env, "grocery"),
            &0u32,
            &make_location(&env),
            &String::from_str(&env, "contact"),
            &Vec::new(&env),
            &Vec::new(&env),
            &false,
        );
        assert!(client.get_merchant(&String::from_str(&env, "m1")).is_some());
    }

    #[test]
    fn test_admin_can_review_trial_merchant() {
        let (env, admin, _) = setup();
        let owner = Address::generate(&env);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.register_merchant(
            &owner,
            &String::from_str(&env, "m2"),
            &String::from_str(&env, "Shop B"),
            &String::from_str(&env, "grocery"),
            &0u32,
            &make_location(&env),
            &String::from_str(&env, "contact"),
            &Vec::new(&env),
            &Vec::new(&env),
            &false,
        );
        client.review_trial_merchant(&admin, &String::from_str(&env, "m2"), &true);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_admin_cannot_review_trial_merchant() {
        let (env, _, ngo) = setup();
        let owner = Address::generate(&env);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.register_merchant(
            &owner,
            &String::from_str(&env, "m3"),
            &String::from_str(&env, "Shop C"),
            &String::from_str(&env, "grocery"),
            &0u32,
            &make_location(&env),
            &String::from_str(&env, "contact"),
            &Vec::new(&env),
            &Vec::new(&env),
            &false,
        );
        client.review_trial_merchant(&ngo, &String::from_str(&env, "m3"), &true);
    }

    #[test]
    fn test_operator_can_settle_balances() {
        let (env, admin, _) = setup();
        let operator = Address::generate(&env);
        rbac::assign_role(&env, &admin, &operator, ROLE_OPERATOR);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.settle_balances(&operator); // must not panic
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_operator_cannot_settle_balances() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.settle_balances(&ngo);
    }

    #[test]
    fn test_operator_can_reset_daily_volumes() {
        let (env, admin, _) = setup();
        let operator = Address::generate(&env);
        rbac::assign_role(&env, &admin, &operator, ROLE_OPERATOR);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.reset_daily_volumes(&operator);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_operator_cannot_reset_daily_volumes() {
        let (env, _, ngo) = setup();
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.reset_daily_volumes(&ngo);
    }

    #[test]
    #[should_panic(expected = "Unauthorized: signer is not the merchant owner")]
    fn test_non_owner_cannot_process_payment() {
        let (env, _, _) = setup();
        let owner = Address::generate(&env);
        let impostor = Address::generate(&env);
        let beneficiary = Address::generate(&env);
        let contract_id = env.register_contract(None, MerchantNetwork);
        let client = crate::MerchantNetworkClient::new(&env, &contract_id);
        client.register_merchant(
            &owner,
            &String::from_str(&env, "m4"),
            &String::from_str(&env, "Shop D"),
            &String::from_str(&env, "grocery"),
            &0u32,
            &make_location(&env),
            &String::from_str(&env, "contact"),
            &Vec::new(&env),
            &Vec::new(&env),
            &true, // fast-track so it's active
        );
        use soroban_sdk::U256;
        client.process_payment(
            &impostor,
            &beneficiary,
            &String::from_str(&env, "m4"),
            &String::from_str(&env, "b1"),
            &U256::from_u64(&env, 10),
            &String::from_str(&env, "USDC"),
            &String::from_str(&env, "food"),
            &0u32,
        );
    }
}

// ── SupplyChainTracker ───────────────────────────────────────────────────────

mod supply_chain_tests {
    use super::*;
    use crate::supply_chain_tracker::{
        AuthorizedRecipient, Location, RecipientPolicy, SupplyChainTracker,
        SupplyChainTrackerClient,
    };
    use soroban_sdk::U256;

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        rbac::seed_initial_roles(&env, &admin, &ngo, &admin, &admin);
        (env, admin, ngo)
    }

    fn client(env: &Env) -> SupplyChainTrackerClient {
        let contract_id = env.register_contract(None, SupplyChainTracker);
        SupplyChainTrackerClient::new(env, &contract_id)
    }

    fn make_location(env: &Env) -> Location {
        Location::from_string(
            String::from_str(env, "0,0"),
            String::from_str(env, "addr"),
            String::from_str(env, "facility"),
            String::from_str(env, "contact"),
            env,
        )
        .unwrap_or_else(|_| panic!("Invalid test location"))
    }

    fn create_shipment(client: &SupplyChainTrackerClient, env: &Env, ngo: &Address, id: &str) {
        client.create_shipment(
            ngo,
            &String::from_str(env, id),
            &String::from_str(env, "donor"),
            &String::from_str(env, "water"),
            &U256::from_u64(200),
            &String::from_str(env, "liters"),
            &make_location(env),
            &make_location(env),
            &(env.ledger().timestamp() + 86400),
            &None,
            &Vec::new(env),
        );
    }

    fn recipient(env: &Env, admin: &Address) -> Address {
        let address = Address::generate(env);
        rbac::assign_role(env, admin, &address, ROLE_RECIPIENT);
        address
    }

    fn authorized(env: &Env, address: &Address, id: &str) -> AuthorizedRecipient {
        AuthorizedRecipient {
            address: address.clone(),
            recipient_id: String::from_str(env, id),
        }
    }

    fn individual_policy(env: &Env, address: &Address, id: &str) -> RecipientPolicy {
        RecipientPolicy::Individual(authorized(env, address, id))
    }

    fn status(client: &SupplyChainTrackerClient, env: &Env, id: &str) -> String {
        client
            .get_shipment(&String::from_str(env, id))
            .unwrap()
            .current_status
    }

    fn has_confirmation(client: &SupplyChainTrackerClient, env: &Env, id: &str) -> bool {
        client
            .get_shipment_history(&String::from_str(env, id))
            .1
            .is_some()
    }

    #[test]
    fn test_ngo_can_create_shipment() {
        let (env, _, ngo) = setup();
        let client = client(&env);
        create_shipment(&client, &env, &ngo, "s1");
        assert!(client.get_shipment(&String::from_str(&env, "s1")).is_some());
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_ngo_cannot_create_shipment() {
        let (env, admin, _) = setup();
        let client = client(&env);
        client.create_shipment(
            &admin,
            &String::from_str(&env, "s2"),
            &String::from_str(&env, "donor2"),
            &String::from_str(&env, "food"),
            &U256::from_u64(500),
            &String::from_str(&env, "kg"),
            &make_location(&env),
            &make_location(&env),
            &(env.ledger().timestamp() + 86400),
            &None,
            &Vec::new(&env),
        );
    }

    #[test]
    fn test_matching_recipient_can_confirm_delivery() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let recipient = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "match");

        client.configure_recipient_policy(
    fn test_recipient_can_confirm_delivery() {
        let (env, admin, ngo) = setup();
        let recipient = Address::generate(&env);
        rbac::assign_role(&env, &admin, &recipient, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, SupplyChainTracker);
        let client = crate::SupplyChainTrackerClient::new(&env, &contract_id);
        client.create_shipment(
            &ngo,
            &String::from_str(&env, "match"),
            &individual_policy(&env, &recipient, "r1"),
        );
        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "match"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert_eq!(
            status(&client, &env, "match"),
            String::from_str(&env, "delivered")
        );
        let confirmation = client
            .get_shipment_history(&String::from_str(&env, "match"))
            .1
            .unwrap();
        assert_eq!(confirmation.recipient_id, String::from_str(&env, "r1"));
        assert_eq!(confirmation.confirmed_by, recipient);
    }

    #[test]
    fn test_wrong_recipient_address_cannot_confirm_delivery() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let intended = recipient(&env, &admin);
        let unrelated = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "wrong_addr");

        client.configure_recipient_policy(
            &ngo,
            &String::from_str(&env, "wrong_addr"),
            &individual_policy(&env, &intended, "r1"),
        );
        let result = client.try_confirm_delivery(
            &unrelated,
            &String::from_str(&env, "wrong_addr"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert!(result.is_err());
        assert_eq!(
            status(&client, &env, "wrong_addr"),
            String::from_str(&env, "in_transit")
        );
        assert!(!has_confirmation(&client, &env, "wrong_addr"));
    }

    #[test]
    fn test_mismatched_recipient_id_cannot_confirm_delivery() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let recipient = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "wrong_id");

        client.configure_recipient_policy(
            &ngo,
            &String::from_str(&env, "wrong_id"),
            &individual_policy(&env, &recipient, "r1"),
        );
        let result = client.try_confirm_delivery(
            &recipient,
            &String::from_str(&env, "wrong_id"),
            &String::from_str(&env, "r2"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert!(result.is_err());
        assert_eq!(
            status(&client, &env, "wrong_id"),
            String::from_str(&env, "in_transit")
        );
        assert!(!has_confirmation(&client, &env, "wrong_id"));
    }

    #[test]
    fn test_unconfigured_recipient_policy_rejects_delivery() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let recipient = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "unconfigured");

        let result = client.try_confirm_delivery(
            &recipient,
            &String::from_str(&env, "unconfigured"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert!(result.is_err());
        assert_eq!(
            status(&client, &env, "unconfigured"),
            String::from_str(&env, "in_transit")
        );
        assert!(!has_confirmation(&client, &env, "unconfigured"));
    }

    #[test]
    fn test_group_policy_allows_authorized_member() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let first = recipient(&env, &admin);
        let second = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "group_ok");

        let mut members = Vec::new(&env);
        members.push_back(authorized(&env, &first, "r1"));
        members.push_back(authorized(&env, &second, "r2"));
        client.configure_recipient_policy(
            &ngo,
            &String::from_str(&env, "group_ok"),
            &RecipientPolicy::Group(members),
        );
        client.confirm_delivery(
            &second,
            &String::from_str(&env, "group_ok"),
            &String::from_str(&env, "r2"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert_eq!(
            status(&client, &env, "group_ok"),
            String::from_str(&env, "delivered")
        );
    }

    #[test]
    fn test_group_policy_rejects_unlisted_address() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let member = recipient(&env, &admin);
        let outsider = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "group_bad");

        let mut members = Vec::new(&env);
        members.push_back(authorized(&env, &member, "r1"));
        client.configure_recipient_policy(
            &ngo,
            &String::from_str(&env, "group_bad"),
            &RecipientPolicy::Group(members),
        );
        let result = client.try_confirm_delivery(
            &outsider,
            &String::from_str(&env, "group_bad"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(200),
            &String::from_str(&env, "good"),
            &Vec::new(&env),
        );

        assert!(result.is_err());
        assert_eq!(
            status(&client, &env, "group_bad"),
            String::from_str(&env, "in_transit")
        );
        assert!(!has_confirmation(&client, &env, "group_bad"));
    }

    #[test]
    fn test_repeated_confirmation_is_rejected_and_history_unchanged() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let recipient = recipient(&env, &admin);
        create_shipment(&client, &env, &ngo, "repeat");

        client.configure_recipient_policy(
            &ngo,
            &String::from_str(&env, "repeat"),
            &individual_policy(&env, &recipient, "r1"),
        );
        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "repeat"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(200),
            &String::from_str(&env, "original"),
            &Vec::new(&env),
        );
        let repeated = client.try_confirm_delivery(
            &recipient,
            &String::from_str(&env, "repeat"),
            &String::from_str(&env, "r1"),
            &U256::from_u64(150),
            &String::from_str(&env, "replacement"),
            &Vec::new(&env),
        );

        assert!(repeated.is_err());
        assert_eq!(
            status(&client, &env, "repeat"),
            String::from_str(&env, "delivered")
        );
        let confirmation = client
            .get_shipment_history(&String::from_str(&env, "repeat"))
            .1
            .unwrap();
        assert_eq!(confirmation.received_quantity, U256::from_u64(200));
        assert_eq!(confirmation.condition_report, String::from_str(&env, "original"));
    }

    #[test]
    fn test_non_creator_cannot_configure_policy() {
        let (env, admin, ngo) = setup();
        let client = client(&env);
        let other_ngo = Address::generate(&env);
        rbac::assign_role(&env, &admin, &other_ngo, ROLE_NGO);
        create_shipment(&client, &env, &ngo, "not_creator");

        let result = client.try_configure_recipient_policy(
            &other_ngo,
            &String::from_str(&env, "not_creator"),
            &RecipientPolicy::Unconfigured,
        );

        assert!(result.is_err());
        assert!(matches!(
            client
                .get_shipment(&String::from_str(&env, "not_creator"))
                .unwrap()
                .recipient_policy,
            RecipientPolicy::Unconfigured
        ));
    }

    #[test]
    fn test_partial_deliveries_accumulate_until_shipment_is_complete() {
        let (env, admin, ngo) = setup();
        let recipient = Address::generate(&env);
        rbac::assign_role(&env, &admin, &recipient, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, SupplyChainTracker);
        let client = crate::SupplyChainTrackerClient::new(&env, &contract_id);
        client.create_shipment(
            &ngo,
            &String::from_str(&env, "s_partial"),
            &String::from_str(&env, "donor"),
            &String::from_str(&env, "water"),
            &U256::from_u64(&env, 10),
            &String::from_str(&env, "liters"),
            &make_location(&env),
            &make_location(&env),
            &(env.ledger().timestamp() + 86400),
            &None,
            &Vec::new(&env),
        );

        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "s_partial"),
            &String::from_str(&env, "recipient"),
            &U256::from_u64(&env, 4),
            &String::from_str(&env, "partial delivery"),
            &Vec::new(&env),
        );
        let shipment = client
            .get_shipment(&String::from_str(&env, "s_partial"))
            .unwrap();
        assert_eq!(
            shipment.current_status,
            String::from_str(&env, "partially_delivered")
        );

        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "s_partial"),
            &String::from_str(&env, "recipient"),
            &U256::from_u64(&env, 6),
            &String::from_str(&env, "remaining delivery"),
            &Vec::new(&env),
        );
        let shipment = client
            .get_shipment(&String::from_str(&env, "s_partial"))
            .unwrap();
        assert_eq!(shipment.current_status, String::from_str(&env, "delivered"));

        let confirmations =
            client.get_delivery_confirmations(&String::from_str(&env, "s_partial"));
        assert_eq!(confirmations.len(), 2);
        let total_received = confirmations
            .iter()
            .fold(U256::from_u64(0), |total, confirmation| {
                total + confirmation.received_quantity
            });
        assert_eq!(total_received, U256::from_u64(&env, 10));
    }

    #[test]
    fn test_invalid_delivery_quantities_and_repeated_confirmations_do_not_change_state() {
        let (env, admin, ngo) = setup();
        let recipient = Address::generate(&env);
        rbac::assign_role(&env, &admin, &recipient, ROLE_RECIPIENT);
        let contract_id = env.register_contract(None, SupplyChainTracker);
        let client = crate::SupplyChainTrackerClient::new(&env, &contract_id);
        client.create_shipment(
            &ngo,
            &String::from_str(&env, "s_bounds"),
            &String::from_str(&env, "donor"),
            &String::from_str(&env, "water"),
            &U256::from_u64(&env, 10),
            &String::from_str(&env, "liters"),
            &make_location(&env),
            &make_location(&env),
            &(env.ledger().timestamp() + 86400),
            &None,
            &Vec::new(&env),
        );

        assert!(client
            .try_confirm_delivery(
                &recipient,
                &String::from_str(&env, "s_bounds"),
                &String::from_str(&env, "recipient"),
                &U256::from_u64(&env, 0),
                &String::from_str(&env, "zero"),
                &Vec::new(&env),
            )
            .is_err());
        assert!(client
            .try_confirm_delivery(
                &recipient,
                &String::from_str(&env, "s_bounds"),
                &String::from_str(&env, "recipient"),
                &U256::from_u64(&env, 11),
                &String::from_str(&env, "over-delivery"),
                &Vec::new(&env),
            )
            .is_err());
        assert!(client
            .get_delivery_confirmations(&String::from_str(&env, "s_bounds"))
            .is_empty());
        let shipment = client
            .get_shipment(&String::from_str(&env, "s_bounds"))
            .unwrap();
        assert_eq!(shipment.current_status, String::from_str(&env, "in_transit"));

        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "s_bounds"),
            &String::from_str(&env, "recipient"),
            &U256::from_u64(&env, 4),
            &String::from_str(&env, "partial"),
            &Vec::new(&env),
        );
        assert!(client
            .try_confirm_delivery(
                &recipient,
                &String::from_str(&env, "s_bounds"),
                &String::from_str(&env, "recipient"),
                &U256::from_u64(&env, 7),
                &String::from_str(&env, "over outstanding"),
                &Vec::new(&env),
            )
            .is_err());
        let shipment = client
            .get_shipment(&String::from_str(&env, "s_bounds"))
            .unwrap();
        assert_eq!(
            shipment.current_status,
            String::from_str(&env, "partially_delivered")
        );
        let confirmations =
            client.get_delivery_confirmations(&String::from_str(&env, "s_bounds"));
        assert_eq!(confirmations.len(), 1);
        assert_eq!(
            confirmations.get(0).unwrap().received_quantity,
            U256::from_u64(&env, 4)
        );

        client.confirm_delivery(
            &recipient,
            &String::from_str(&env, "s_bounds"),
            &String::from_str(&env, "recipient"),
            &U256::from_u64(&env, 6),
            &String::from_str(&env, "complete"),
            &Vec::new(&env),
        );
        assert!(client
            .try_confirm_delivery(
                &recipient,
                &String::from_str(&env, "s_bounds"),
                &String::from_str(&env, "recipient"),
                &U256::from_u64(&env, 1),
                &String::from_str(&env, "repeated after completion"),
                &Vec::new(&env),
            )
            .is_err());
        let confirmations =
            client.get_delivery_confirmations(&String::from_str(&env, "s_bounds"));
        assert_eq!(confirmations.len(), 2);
        let shipment = client
            .get_shipment(&String::from_str(&env, "s_bounds"))
            .unwrap();
        assert_eq!(shipment.current_status, String::from_str(&env, "delivered"));
    }
}

// ── AntiFraud ────────────────────────────────────────────────────────────────

mod anti_fraud_tests {
    use super::*;
    use crate::AntiFraud;
    use soroban_sdk::U256;

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let auditor = Address::generate(&env);
        rbac::seed_initial_roles(&env, &admin, &admin, &admin, &admin);
        rbac::assign_role(&env, &admin, &auditor, ROLE_AUDITOR);
        (env, admin, auditor)
    }

    #[test]
    fn test_auditor_can_review_transaction() {
        let (env, _, auditor) = setup();
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        // review a non-existent tx — should silently succeed (no-op)
        client.review_transaction(
            &auditor,
            &String::from_str(&env, "susp_abc"),
            &String::from_str(&env, "cleared"),
            &String::from_str(&env, "looks fine"),
        );
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_auditor_cannot_review_transaction() {
        let (env, admin, _) = setup();
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        client.review_transaction(
            &admin,
            &String::from_str(&env, "susp_xyz"),
            &String::from_str(&env, "blocked"),
            &String::from_str(&env, "suspicious"),
        );
    }

    #[test]
    fn test_auditor_can_get_high_risk_entities() {
        let (env, _, auditor) = setup();
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        let result = client.get_high_risk_entities(&auditor, &50u32);
        assert_eq!(result.len(), 0); // empty — no profiles yet
    }

    #[test]
    #[should_panic(expected = "Unauthorized: missing required role")]
    fn test_non_auditor_cannot_get_high_risk_entities() {
        let (env, admin, _) = setup();
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        client.get_high_risk_entities(&admin, &50u32);
    }

    #[test]
    fn test_any_authenticated_caller_can_monitor_transaction() {
        let (env, _, _) = setup();
        let caller = Address::generate(&env);
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        let (ok, _) = client.monitor_transaction(
            &caller,
            &String::from_str(&env, "b1"),
            &String::from_str(&env, "m1"),
            &U256::from_u64(&env, 50),
            &env.ledger().timestamp(),
            &String::from_str(&env, "txhash123"),
        );
        assert!(ok);
    }

    #[test]
    fn test_any_authenticated_caller_can_register_beneficiary_check() {
        let (env, _, _) = setup();
        let caller = Address::generate(&env);
        let contract_id = env.register_contract(None, AntiFraud);
        let client = crate::AntiFraudClient::new(&env, &contract_id);
        let (ok, _) = client.register_beneficiary_check(
            &caller,
            &String::from_str(&env, "b2"),
            &Vec::new(&env),
            &String::from_str(&env, "camp_a"),
            &String::from_str(&env, "device_fingerprint_12345"),
        );
        assert!(ok);
    }
}

// ── AidRegistry — Batch Disbursement ────────────────────────────────────────

mod batch_disbursement_tests {
    use super::*;
    use crate::AidRegistry;
    use soroban_sdk::{U256, Vec};

    fn setup_fund(env: &Env) -> (Address, Address, String) {
        let admin = Address::generate(env);
        let signer = Address::generate(env);
        let fund_id = String::from_str(env, "fund_batch_test");

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(env);
        signers.push_back(signer.clone());

        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(env, "Batch Test Fund"),
            &String::from_str(env, "Fund for batch tests"),
            &U256::from_u64(env, 10_000),
            &String::from_str(env, "manual"),
            &String::from_str(env, "global"),
            &(env.ledger().timestamp() + 86_400),
            &signers,
            &1u32,
        );

        (admin, signer, fund_id)
    }

    fn make_entries(env: &Env, count: u32, amount: u64) -> Vec<(Address, U256, String)> {
        let mut entries = Vec::new(env);
        for i in 0..count {
            entries.push_back((
                Address::generate(env),
                U256::from_u64(env, amount),
                String::from_str(env, &format!("purpose_{}", i)),
            ));
        }
        entries
    }

    #[test]
    fn test_batch_disbursement_succeeds() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        // Re-create fund on this contract instance
        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Batch Test Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400),
            &signers,
            &1u32,
        );

        let entries = make_entries(&env, 3, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer.clone());

        let ids = client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
        assert_eq!(ids.len(), 3);

        // Fund released amount should be 300
        let (_, _, released, _, _) = client.get_fund_status(&fund_id);
        assert_eq!(released, U256::from_u64(&env, 300));
    }

    #[test]
    #[should_panic(expected = "Batch must contain at least one entry")]
    fn test_batch_empty_entries_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        let empty: Vec<(Address, U256, String)> = Vec::new(&env);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &empty, &approvers);
    }

    #[test]
    #[should_panic(expected = "Insufficient funds in pool")]
    fn test_batch_insufficient_funds_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 100), // only 100 available
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        // Try to disburse 3 × 100 = 300 from a 100-unit fund
        let entries = make_entries(&env, 3, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    #[should_panic(expected = "Insufficient signatures")]
    fn test_batch_insufficient_signatures_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &2u32, // require 2 sigs
        );

        let entries = make_entries(&env, 1, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer); // only 1 approver, need 2
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    #[should_panic(expected = "Unauthorized approver")]
    fn test_batch_unauthorized_approver_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        let entries = make_entries(&env, 1, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(Address::generate(&env)); // random, not in release_triggers
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    #[should_panic(expected = "Duplicate beneficiary in batch")]
    fn test_batch_duplicate_beneficiary_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        let dup = Address::generate(&env);
        let mut entries: Vec<(Address, U256, String)> = Vec::new(&env);
        entries.push_back((dup.clone(), U256::from_u64(&env, 100), String::from_str(&env, "p1")));
        entries.push_back((dup.clone(), U256::from_u64(&env, 100), String::from_str(&env, "p2")));

        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    #[should_panic(expected = "Fund is not active")]
    fn test_batch_inactive_fund_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        // Create fund that is already expired
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );
        // Archive it to make it inactive
        client.archive_fund(&admin, &fund_id, &String::from_str(&env, "test"));

        let entries = make_entries(&env, 1, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    fn test_batch_disbursement_records_stored() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        let entries = make_entries(&env, 2, 50);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);

        let records = client.get_disbursements(&fund_id);
        assert_eq!(records.len(), 2);
    }

    #[test]
    fn test_single_disbursement_still_works_after_batch() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_fund(&env);

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin, &fund_id,
            &String::from_str(&env, "F"), &String::from_str(&env, "D"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"), &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 86_400), &signers, &1u32,
        );

        // Batch first
        let entries = make_entries(&env, 2, 100);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer.clone());
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);

        // Then single
        let beneficiary = Address::generate(&env);
        let mut single_approvers: Vec<Address> = Vec::new(&env);
        single_approvers.push_back(signer.clone());
        client.submit_disbursement(
            &admin, &fund_id, &beneficiary,
            &U256::from_u64(&env, 50),
            &String::from_str(&env, "single"),
            &single_approvers,
        );

        let (_, _, released, _, _) = client.get_fund_status(&fund_id);
        assert_eq!(released, U256::from_u64(&env, 250)); // 200 batch + 50 single
    }
}

// ── AidRegistry — Expiry Enforcement ────────────────────────────────────────

mod fund_expiry_tests {
    use super::*;
    use crate::AidRegistry;
    use soroban_sdk::{testutils::Ledger as _, U256, Vec};

    fn setup_expiring_fund(env: &Env, ttl_secs: u64) -> (Address, Address, String) {
        let admin = Address::generate(env);
        let signer = Address::generate(env);
        let fund_id = String::from_str(env, "fund_expiry_test");

        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(env);
        signers.push_back(signer.clone());

        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(env, "Expiring Fund"),
            &String::from_str(env, "Fund used to test expiry enforcement"),
            &U256::from_u64(env, 10_000),
            &String::from_str(env, "manual"),
            &String::from_str(env, "global"),
            &(env.ledger().timestamp() + ttl_secs),
            &signers,
            &1u32,
        );

        (admin, signer, fund_id)
    }

    fn advance_past_expiry(env: &Env, ttl_secs: u64) {
        env.ledger().set_timestamp(env.ledger().timestamp() + ttl_secs + 1);
    }

    #[test]
    #[should_panic(expected = "Fund has expired")]
    fn test_submit_disbursement_rejects_expired_fund_before_cleanup() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_expiring_fund(&env, 100);
        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        // Recreate the fund on the contract instance used by the client.
        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Expiring Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 100),
            &signers,
            &1u32,
        );

        advance_past_expiry(&env, 100);

        let beneficiary = Address::generate(&env);
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_disbursement(
            &admin,
            &fund_id,
            &beneficiary,
            &U256::from_u64(&env, 50),
            &String::from_str(&env, "late disbursement"),
            &approvers,
        );
    }

    #[test]
    #[should_panic(expected = "Fund has expired")]
    fn test_submit_batch_disbursement_rejects_expired_fund_before_cleanup() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_expiring_fund(&env, 100);
        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Expiring Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 100),
            &signers,
            &1u32,
        );

        advance_past_expiry(&env, 100);

        let mut entries: Vec<(Address, U256, String)> = Vec::new(&env);
        entries.push_back((
            Address::generate(&env),
            U256::from_u64(&env, 100),
            String::from_str(&env, "late batch"),
        ));
        let mut approvers: Vec<Address> = Vec::new(&env);
        approvers.push_back(signer);
        client.submit_batch_disbursement(&admin, &fund_id, &entries, &approvers);
    }

    #[test]
    #[should_panic(expected = "Fund has expired")]
    fn test_release_path_rejects_expired_fund_before_cleanup() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_expiring_fund(&env, 100);
        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Expiring Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 100),
            &signers,
            &1u32,
        );

        advance_past_expiry(&env, 100);

        // Release path must enforce expiry even though cleanup was never called.
        client.release_funds(&admin, &fund_id, &U256::from_u64(&env, 10));
    }

    #[test]
    #[should_panic(expected = "Fund has expired")]
    fn test_recall_path_rejects_expired_fund_before_cleanup() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_expiring_fund(&env, 100);
        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Expiring Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 100),
            &signers,
            &1u32,
        );

        advance_past_expiry(&env, 100);

        // Recall path must enforce expiry even though cleanup was never called.
        client.recall_funds(&admin, &fund_id);
    }

    #[test]
    fn test_cleanup_expired_funds_marks_fund_inactive_and_matches_predicate() {
        let env = Env::default();
        env.mock_all_auths();
        let (admin, signer, fund_id) = setup_expiring_fund(&env, 100);
        let contract_id = env.register_contract(None, AidRegistry);
        let client = crate::AidRegistryClient::new(&env, &contract_id);

        let mut signers: Vec<Address> = Vec::new(&env);
        signers.push_back(signer.clone());
        client.create_fund(
            &admin,
            &fund_id,
            &String::from_str(&env, "Expiring Fund"),
            &String::from_str(&env, "desc"),
            &U256::from_u64(&env, 10_000),
            &String::from_str(&env, "manual"),
            &String::from_str(&env, "global"),
            &(env.ledger().timestamp() + 100),
            &signers,
            &1u32,
        );

        // Before expiry the fund is active and the shared predicate agrees.
        let (is_active, _, _, _, _) = client.get_fund_status(&fund_id);
        assert!(is_active);
        assert!(client.is_fund_usable(&fund_id));

        advance_past_expiry(&env, 100);

        // Predicate reports unusable immediately, before cleanup runs.
        assert!(!client.is_fund_usable(&fund_id));

        // Cleanup transitions the stored flag to inactive.
        client.cleanup_expired_funds(&admin);
        let (is_active_after, _, _, _, _) = client.get_fund_status(&fund_id);
        assert!(!is_active_after);
        assert!(!client.is_fund_usable(&fund_id));
    }
}
