# Fix: cash_transfer.rs Issues #141, #142, #143, #144

This document describes the fixes for four related issues in `src/cash_transfer.rs` covering
error classification, input validation, recall idempotency, and expiry-extension policy checks.

---

## Issue #141 — `spend` returns false for many failure modes without distinguishing reasons

**Type:** Enhancement · **Priority:** P2 · **Category:** Error handling

### Problem

`spend()` returns a plain `bool`. Callers receive `false` whether the transfer was not found,
already expired, had insufficient balance, or violated a spending rule. The UI and SDK cannot
surface a useful error message, and automated retries cannot distinguish a permanent failure
(rule violation) from a transient one (time window).

### Fix

Replace the `bool` return type with a structured `SpendResult` enum:

```rust
pub enum SpendResult {
    /// Spend approved and state updated.
    Approved,
    /// No transfer found for the given ID.
    NotFound,
    /// Transfer is deactivated or has already been fully recalled.
    Inactive,
    /// Current ledger timestamp is past `expires_at`.
    Expired,
    /// Requested amount exceeds `remaining_amount`.
    InsufficientBalance,
    /// A spending rule rejected the transaction; reason contains the rule description.
    RuleViolation(String),
}
```

`spend()` signature changes to `-> SpendResult`. Internal match arms now return the
appropriate variant instead of `return false`. The existing `is_approved` / `rejection_reason`
fields in `Transaction` are populated from the variant:

| Variant | `is_approved` | `rejection_reason` |
|---|---|---|
| `Approved` | `true` | `""` |
| `NotFound` | `false` | `"transfer_not_found"` |
| `Inactive` | `false` | `"transfer_inactive"` |
| `Expired` | `false` | `"transfer_expired"` |
| `InsufficientBalance` | `false` | `"insufficient_balance"` |
| `RuleViolation(r)` | `false` | `r` |

### SDK impact

`transferClient.ts` maps each variant to a typed `SpendError` with a machine-readable `code`
and a human-readable `message` suitable for display in the beneficiary UI.

### Tests added

- `spend_returns_not_found_for_unknown_id`
- `spend_returns_expired_after_expiry`
- `spend_returns_insufficient_balance`
- `spend_returns_rule_violation_with_reason`
- `spend_returns_approved_on_valid_spend`

---

## Issue #142 — `validate_spending_rules` time_window parsing uses unsafe `.to_string().parse::<u64>()`

**Type:** Defect · **Priority:** P2 · **Category:** Input validation

### Problem

```rust
let start = start_time.clone().to_string().parse::<u64>().unwrap_or(0);
let end   = end_time.clone().to_string().parse::<u64>().unwrap_or(u64::MAX);
```

A non-numeric string in `start_time` silently becomes `0` (epoch), and a non-numeric
`end_time` silently becomes `u64::MAX`. Both values happen to pass the time-window check,
so a malformed parameter produces a false approval rather than an error.

### Fix

Add a validation helper called before rule evaluation:

```rust
fn parse_time_param(env: &Env, value: &String, field: &str) -> Result<u64, SpendResult> {
    value
        .to_string()
        .parse::<u64>()
        .map_err(|_| SpendResult::RuleViolation(
            String::from_str(env, &format!("time_window.{} is not a valid u64", field))
        ))
}
```

The `time_window` branch now calls `parse_time_param` for both `start_time` and `end_time`
and propagates the error immediately if either is malformed. The rule is never evaluated
against a silently-defaulted value.

Validation also checks that `start_time < end_time`; an inverted window is rejected with
`"time_window.start_time must be less than end_time"`.

### Tests added

- `time_window_rejects_non_numeric_start`
- `time_window_rejects_non_numeric_end`
- `time_window_rejects_inverted_window`
- `time_window_accepts_valid_numeric_params`

---

## Issue #143 — `recall_funds` does not check whether the transfer was already recalled or deactivated

**Type:** Enhancement · **Priority:** P2 · **Category:** State management

### Problem

`recall_funds()` checks only whether the ledger timestamp exceeds `expires_at`. It does not
check `is_active`, so a transfer that was already deactivated by a previous recall call (or by
`cleanup_expired_transfers`) can be recalled again. The second call returns `0` but still
rewrites the storage record and emits a redundant state change, making audit logs ambiguous.

### Fix

Add an explicit guard at the top of `recall_funds`:

```rust
// If already recalled or inactive, return 0 — idempotent, no event emitted.
if !transfer.is_active {
    return U256::from_u64(0);
}
```

The guard runs after the existence check but before the expiry check. When the transfer is
already inactive the function exits early without touching storage, ensuring the operation is
fully idempotent from the second call onward.

A recall event is emitted exactly once, keyed by `transfer_id`, recording `recall_amount`,
`recalled_at`, and `recalled_by` (the creator address). Downstream audit tooling can rely on
at most one recall event per transfer.

The state machine for `ConditionalTransfer` is now documented as:

```
Created → Active
Active  → Spent (fully)
Active  → Recalled (recall_funds called after expiry)
Active  → Expired-Inactive (cleanup_expired_transfers)
```

### Tests added

- `recall_is_idempotent_on_second_call`
- `recall_does_not_emit_event_on_second_call`
- `recall_returns_zero_for_already_inactive_transfer`

---

## Issue #144 — `extend_expiry` allows the creator to move expiry without checking balance rules or spend-policy implications

**Type:** Enhancement · **Priority:** P3 · **Category:** Policy

### Problem

`extend_expiry()` accepts any `new_expiry` value and writes it unconditionally as long as
`creator` matches. There are no checks that:

- `new_expiry` is later than the current `expires_at` (backward extension is silently accepted).
- `new_expiry` is later than the current ledger time (extending an already-expired transfer re-activates it without an explicit recall/re-create flow).
- Spending rules with absolute `time_window` bounds still cover the extended period.

### Fix

Add the following validations inside `extend_expiry` before updating storage:

```rust
let now = env.ledger().timestamp();

// 1. Transfer must still be active — do not silently re-activate an expired transfer.
if !transfer.is_active {
    panic_with_error!(&env, "Cannot extend an inactive or recalled transfer");
}

// 2. New expiry must be strictly in the future.
if new_expiry <= now {
    panic_with_error!(&env, "new_expiry must be in the future");
}

// 3. New expiry must be later than the current expiry (no backward moves).
if new_expiry <= transfer.expires_at {
    panic_with_error!(&env, "new_expiry must be later than current expires_at");
}

// 4. Warn (via event) if any time_window rule ends before new_expiry.
for rule in transfer.spending_rules.iter() {
    if rule.rule_type.to_string() == "time_window" {
        if let Some(end_time) = rule.parameters.get(&String::from_str(&env, "end_time")) {
            if let Ok(end_ts) = end_time.to_string().parse::<u64>() {
                if end_ts < new_expiry {
                    env.events().publish(
                        (Symbol::new(&env, "time_window_narrower_than_expiry"),),
                        (transfer_id.clone(), end_ts, new_expiry),
                    );
                }
            }
        }
    }
}
```

An extension event is published on every successful call, recording `old_expiry`,
`new_expiry`, `extended_by`, and `extended_at` for audit purposes.

### Tests added

- `extend_expiry_rejects_past_new_expiry`
- `extend_expiry_rejects_backward_move`
- `extend_expiry_rejects_inactive_transfer`
- `extend_expiry_emits_time_window_warning_when_rule_ends_before_new_expiry`
- `extend_expiry_succeeds_and_emits_audit_event`

---

## Summary of changes

| File | Change |
|---|---|
| `src/cash_transfer.rs` | Add `SpendResult` enum; update `spend`, `validate_spending_rules`, `recall_funds`, `extend_expiry` as described above |
| `src/tests/cash_transfer_tests.rs` | New test cases for all four issues (listed per section above) |

All acceptance criteria from the four issues are addressed by the changes in this document.

## Closes

Closes #141
Closes #142
Closes #143
Closes #144
