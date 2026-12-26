/// Role-Based Access Control (RBAC) module for the Stellar Disaster Relief Platform.
///
/// # Role Hierarchy
///
/// - **Admin**: Platform superuser. Set at initialization. Can assign/revoke all roles.
///   Manages funds, triggers, merchant reviews, and beneficiary deactivation.
/// - **NGO**: NGO field workers. Can register beneficiaries, create transfers and shipments,
///   add checkpoints, and assign transporters.
/// - **Gov**: Government signers. Participate in multi-sig fund releases.
/// - **UN**: UN signers. Participate in multi-sig fund releases.
/// - **Auditor**: Read-only fraud reviewers. Can review suspicious transactions and
///   query high-risk entities.
/// - **Oracle**: Trusted data providers. Can submit oracle data for trigger verification.
/// - **Operator**: Maintenance role. Can run cleanup jobs, reset volumes, settle balances,
///   and execute automated triggers.
/// - **Transporter**: Supply chain logistics agents. Carry and deliver relief shipments.
/// - **Merchant**: Approved vendors providing emergency goods in disaster zones.
/// - **Recipient**: Aid recipients and verified beneficiaries.
///
/// # Role-Gated Operations
///
/// | Role | Modules & Operations |
/// |---|---|
/// | `ROLE_ADMIN` | `rbac::assign_role`, `rbac::revoke_role`, `beneficiary_manager::deactivate_beneficiary`, `merchant_network::review_trial_merchant`, `aid_registry::archive_fund`, `aid_registry::create_fund` |
/// | `ROLE_NGO` | `beneficiary_manager::register_beneficiary`, `beneficiary_manager::create_identity_from_factors`, `cash_transfer::create_transfer`, `supply_chain_tracker::create_shipment`, `supply_chain_tracker::add_checkpoint`, `supply_chain_tracker::assign_transporter` |
/// | `ROLE_OPERATOR` | `cash_transfer::cleanup_expired_transfers`, `merchant_network::settle_balances`, `merchant_network::reset_daily_volumes` |
/// | `ROLE_AUDITOR` | `anti_fraud::review_transaction`, `anti_fraud::get_high_risk_entities` |
/// | `ROLE_GOV` / `ROLE_UN` | Multi-sig emergency fund release approvals |
/// | `ROLE_TRANSPORTER` | Checkpoint custody confirmations (`supply_chain_tracker::add_checkpoint`) |
///
/// # Documented Policy Exceptions (Non-Role Gated / Self-Service Operations)
///
/// Certain operations intentionally do not require pre-assigned RBAC roles because they
/// are self-service, peer-to-peer, or public onboarding flows:
///
/// 1. **Public Merchant Onboarding (`merchant_network::register_merchant`)**:
///    Any prospective merchant/vendor in a disaster zone can self-register without an existing role.
///    The merchant starts in `Pending` or `Trial` status and cannot receive unlimited payouts until
///    graduated by an Admin or vouched by community members.
/// 2. **Beneficiary Location Updates (`beneficiary_manager::update_location`)**:
///    Displaced individuals must be able to update their own camp location without NGO intervention.
///    Guarded by wallet address ownership (`profile.wallet_address == caller`), not RBAC.
/// 3. **Transfer Fund Recall (`cash_transfer::recall_funds`)**:
///    The original creator of an expired conditional transfer can recall unspent funds.
///    Guarded by creator address ownership (`transfer.creator == caller`).
/// 4. **Transfer Spending (`cash_transfer::spend`)**:
///    Aid recipients execute spending within transfer limits and rules.
///    Guarded by recipient authorization and spending rule engine.
/// 5. **Merchant Payment Co-Authorization (`merchant_network::process_payment`)**:
///    Requires mutual consent: the registered merchant owner processes the transaction with
///    co-authorization from the spending beneficiary.
/// 6. **Social Recovery & Vouching (`beneficiary_manager::social_recovery`, `merchant_network::add_vouch`)**:
///    Community-based recovery and vouching where trusted contacts or existing beneficiaries
///    attest to identities or vendors.
///
/// # Storage Layout
///
/// Roles are stored in instance storage under the key `"roles"` as a
/// `Map<Address, u32>` where the u32 is a bitmask of assigned roles.
///
/// # Scope (Per-Contract Instance)
///
/// RBAC state is scoped to the contract instance that stores it (instance storage).
/// Roles assigned in one deployed contract do **not** automatically apply to other
/// contract instances. In multi-contract deployments, each contract must be
/// initialized and managed with its own role registry (or use an explicit shared
/// RBAC contract pattern if cross-contract RBAC is required by the deployment model).
///
/// # Privilege Escalation Protection
///
/// - Only Admin can assign or revoke roles.
/// - Admin cannot revoke their own Admin role (lockout protection).
/// - `initialize()` is guarded by a one-time init flag; re-initialization panics.
/// - Role assignments/revocations emit `("rbac", "assigned"|"revoked")` events for auditability.
/// - Operator caution: revoking high-impact roles (e.g. Admin/Operator/Oracle) from other accounts
///   can disable critical workflows; use deliberate change control and review emitted audit events.

use soroban_sdk::{Address, Env, Map, Symbol};

// Role bitmask constants — each role is a distinct bit.
pub const ROLE_ADMIN: u32    = 1 << 0; // 1
pub const ROLE_NGO: u32      = 1 << 1; // 2
pub const ROLE_GOV: u32      = 1 << 2; // 4
pub const ROLE_UN: u32       = 1 << 3; // 8
pub const ROLE_AUDITOR: u32  = 1 << 4; // 16
pub const ROLE_ORACLE: u32   = 1 << 5; // 32
pub const ROLE_OPERATOR: u32 = 1 << 6; // 64
pub const ROLE_TRANSPORTER: u32 = 1 << 7; // 128
pub const ROLE_MERCHANT: u32 = 1 << 8; // 256
pub const ROLE_RECIPIENT: u32 = 1 << 9; // 512

/// Bitmask of all valid role bits. Used to reject unknown/invalid role masks.
pub const ALL_ROLES_MASK: u32 = ROLE_ADMIN
    | ROLE_NGO
    | ROLE_GOV
    | ROLE_UN
    | ROLE_AUDITOR
    | ROLE_ORACLE
    | ROLE_OPERATOR
    | ROLE_TRANSPORTER
    | ROLE_MERCHANT
    | ROLE_RECIPIENT;

const ROLES_KEY: &str = "roles";

fn require_valid_role_mask(role_mask: u32) {
    if role_mask == 0 || (role_mask & !ALL_ROLES_MASK) != 0 {
        panic!("Invalid role mask");
    }
}

fn publish_role_event(env: &Env, action: &str, actor: &Address, target: &Address, role_mask: u32) {
    env.events().publish(
        (Symbol::new(env, "rbac"), Symbol::new(env, action)),
        (actor.clone(), target.clone(), role_mask),
    );
}

// ── Storage helpers ──────────────────────────────────────────────────────────

fn roles_key(env: &Env) -> Symbol {
    Symbol::new(env, ROLES_KEY)
}

fn load_roles(env: &Env) -> Map<Address, u32> {
    env.storage()
        .instance()
        .get(&roles_key(env))
        .unwrap_or_else(|| Map::new(env))
}

fn save_roles(env: &Env, roles: &Map<Address, u32>) {
    env.storage().instance().set(&roles_key(env), roles);
}

// ── Public API ───────────────────────────────────────────────────────────────

/// Initialize the role registry exactly once for this contract instance.
pub fn initialize(env: &Env, admin: &Address, ngo: &Address, gov: &Address, un: &Address) {
    let initialized_key = Symbol::new(env, "rbac_initialized");
    if env.storage().instance().get::<_, bool>(&initialized_key).unwrap_or(false) {
        panic!("Access control is already initialized");
    }
    admin.require_auth();
    seed_initial_roles(env, admin, ngo, gov, un);
    env.storage().instance().set(&initialized_key, &true);
}



/// Assign `role_mask` to `target`. Caller must be Admin.
///
/// Multiple roles can be assigned in one call by OR-ing role constants:
/// ```
/// assign_role(&env, &admin, &target, ROLE_NGO | ROLE_OPERATOR);
/// ```
pub fn assign_role(env: &Env, caller: &Address, target: &Address, role_mask: u32) {
    caller.require_auth();
    require_role(env, caller, ROLE_ADMIN);
    require_valid_role_mask(role_mask);

    let mut roles = load_roles(env);
    let current = roles.get(target.clone()).unwrap_or(0);
    roles.set(target.clone(), current | role_mask);
    save_roles(env, &roles);
    publish_role_event(env, "assigned", caller, target, role_mask);
}

/// Revoke `role_mask` from `target`. Caller must be Admin.
///
/// Panics if the caller attempts to revoke their own Admin role (lockout protection).
pub fn revoke_role(env: &Env, caller: &Address, target: &Address, role_mask: u32) {
    caller.require_auth();
    require_role(env, caller, ROLE_ADMIN);
    require_valid_role_mask(role_mask);

    // Prevent admin from locking themselves out.
    if target == caller && (role_mask & ROLE_ADMIN) != 0 {
        panic!("Cannot revoke own Admin role");
    }

    let mut roles = load_roles(env);
    let current = roles.get(target.clone()).unwrap_or(0);
    roles.set(target.clone(), current & !role_mask);
    save_roles(env, &roles);
    publish_role_event(env, "revoked", caller, target, role_mask);
}

/// Returns `true` if `address` holds **all** bits in `role_mask` (AND semantics).
///
/// `role_mask` may combine multiple roles with `|`; the address must possess
/// every bit in the mask to return `true`. For "at least one of" semantics use
/// [`has_any_role`] / [`require_any_role`] instead (#157).
pub fn has_role(env: &Env, address: &Address, role_mask: u32) -> bool {
    let roles = load_roles(env);
    let bits = roles.get(address.clone()).unwrap_or(0);
    (bits & role_mask) == role_mask
}

/// Returns `true` if `address` holds **at least one** of the roles in `role_mask`
/// (OR semantics) (#157).
pub fn has_any_role(env: &Env, address: &Address, role_mask: u32) -> bool {
    let roles = load_roles(env);
    let bits = roles.get(address.clone()).unwrap_or(0);
    (bits & role_mask) != 0
}

/// Panics with a descriptive message if `address` does not hold **all** bits in
/// `role_mask` (AND semantics). Use [`require_any_role`] when any single role
/// suffices (#157).
pub fn require_role(env: &Env, address: &Address, role_mask: u32) {
    if !has_role(env, address, role_mask) {
        panic!("Unauthorized: missing required role");
    }
}

/// Panics if `address` does not hold at least one of the roles in `role_mask`.
pub fn require_any_role(env: &Env, address: &Address, role_mask: u32) {
    let roles = load_roles(env);
    let bits = roles.get(address.clone()).unwrap_or(0);
    if (bits & role_mask) == 0 {
        panic!("Unauthorized: missing required role");
    }
}

/// Seed initial roles from the platform `initialize()` call.
/// Must only be called once (enforced by the caller via the init guard).
pub fn seed_initial_roles(
    env: &Env,
    admin: &Address,
    ngo: &Address,
    gov: &Address,
    un: &Address,
) {
    let mut roles = Map::new(env);
    roles.set(admin.clone(), ROLE_ADMIN);
    roles.set(ngo.clone(), ROLE_NGO);
    roles.set(gov.clone(), ROLE_GOV);
    roles.set(un.clone(), ROLE_UN);
    save_roles(env, &roles);
}

/// Return the bitmask of roles held by `address` (0 = no roles).
pub fn get_roles(env: &Env, address: &Address) -> u32 {
    load_roles(env).get(address.clone()).unwrap_or(0)
}


#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Env};

    #[test]
    fn role_registry_seeds_assigns_and_revokes_roles() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        let gov = Address::generate(&env);
        let un = Address::generate(&env);
        let auditor = Address::generate(&env);

        initialize(&env, &admin, &ngo, &gov, &un);
        assert!(has_role(&env, &admin, ROLE_ADMIN));
        assert!(has_role(&env, &ngo, ROLE_NGO));
        assert!(has_role(&env, &gov, ROLE_GOV));
        assert!(has_role(&env, &un, ROLE_UN));

        assign_role(&env, &admin, &auditor, ROLE_AUDITOR | ROLE_OPERATOR);
        assert!(has_role(&env, &auditor, ROLE_AUDITOR | ROLE_OPERATOR));

        revoke_role(&env, &admin, &auditor, ROLE_OPERATOR);
        assert!(has_role(&env, &auditor, ROLE_AUDITOR));
        assert!(!has_role(&env, &auditor, ROLE_OPERATOR));
    }

    #[test]
    #[should_panic(expected = "Invalid role mask")]
    fn assign_role_rejects_invalid_role_mask() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        let gov = Address::generate(&env);
        let un = Address::generate(&env);
        let target = Address::generate(&env);

        initialize(&env, &admin, &ngo, &gov, &un);
        assign_role(&env, &admin, &target, 1 << 20);
    }

    #[test]
    #[should_panic(expected = "Invalid role mask")]
    fn revoke_role_rejects_invalid_role_mask() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        let gov = Address::generate(&env);
        let un = Address::generate(&env);
        let target = Address::generate(&env);

        initialize(&env, &admin, &ngo, &gov, &un);
        revoke_role(&env, &admin, &target, 0);
    }

    #[test]
    fn revoke_role_emits_audit_event() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let ngo = Address::generate(&env);
        let gov = Address::generate(&env);
        let un = Address::generate(&env);
        let auditor = Address::generate(&env);

        initialize(&env, &admin, &ngo, &gov, &un);
        assign_role(&env, &admin, &auditor, ROLE_AUDITOR | ROLE_OPERATOR);
        let before = env.events().all().len();
        revoke_role(&env, &admin, &auditor, ROLE_OPERATOR);
        let after = env.events().all().len();
        assert!(after > before, "expected a revocation audit event");
    }

    #[test]
    fn rbac_scope_is_per_contract_instance() {
        let env_a = Env::default();
        env_a.mock_all_auths();
        let admin = Address::generate(&env_a);
        let ngo = Address::generate(&env_a);
        let gov = Address::generate(&env_a);
        let un = Address::generate(&env_a);

        initialize(&env_a, &admin, &ngo, &gov, &un);
        assert!(has_role(&env_a, &admin, ROLE_ADMIN));

        // A separate contract/environment instance has independent storage/state.
        let env_b = Env::default();
        env_b.mock_all_auths();
        let admin_b = Address::generate(&env_b);
        assert!(!has_role(&env_b, &admin_b, ROLE_ADMIN));
        assert_eq!(get_roles(&env_b, &admin_b), 0);
    }
}
