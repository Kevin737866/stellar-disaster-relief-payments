# Spending-Rule Schema Validation for Conditional Transfers

Resolves #146.

Affected component: `src/cash_transfer.rs` (`SpendingRule`, `create_transfer`, `validate_spending_rules`, `spend`) and its contract tests.

## Problem

`SpendingRule` is a stringly-typed structure:

```rust
pub struct SpendingRule {
    pub rule_type: String,             // "category_limit", "merchant_whitelist", "time_window", "location_based"
    pub parameters: Map<String, String>,
    pub limit: U256,
    pub current_usage: U256,
}
```

`create_transfer` accepts any `Vec<SpendingRule>` and persists it without inspection. As a result:

- An unrecognized `rule_type` (typo such as `"category_limits"`) is stored as if it were a real restriction and is silently skipped by the `_ => {}` arm in `validate_spending_rules`, so the transfer behaves as if the rule did not exist.
- A known rule type whose `parameters` map is missing its key (`category`, `location`, `start_time`/`end_time`) also evaluates as "no constraint": every `parameters.get(...)` miss falls through without recording a rejection.
- `time_window` values are parsed with `unwrap_or(0)` / `unwrap_or(u64::MAX)`, so a malformed timestamp quietly widens the window instead of failing.
- Extra keys that the evaluator never reads are accepted, which hides misconfigurations from the transfer creator.

In all of these cases the transfer is created and reported as rule-bound while the actual on-chain enforcement is weaker than intended. That is the "rule evaluation can silently skip" failure described in the issue.

## Resolution

Define one explicit schema per supported rule type and enforce it at the trust boundary where rules enter the contract: `create_transfer` (and any future rule-mutating entry point). A rule that does not satisfy its schema is rejected with an actionable error at creation time, so a stored `ConditionalTransfer` can only ever contain rules the evaluator is guaranteed to understand and match.

### 1. Rule schemas

For each rule type, the table below is the authoritative contract. "Required" keys must be present, non-empty, and parseable in the documented format. Unknown keys are rejected rather than ignored, so a stored rule never carries payload the evaluator cannot account for.

| Rule type | Required keys | Value format | Validation rules |
|---|---|---|---|
| `category_limit` | `category`, `limit` semantics via the `limit` field | `category`: non-empty string matched exactly against the transaction `category` | `limit > 0`; `current_usage == 0` at creation; exactly one `category` key |
| `merchant_whitelist` | `merchants` | comma-separated non-empty merchant IDs (`"M1,M7"`), stored under the single `merchants` key | at least one ID; no empty segments; duplicates rejected |
| `time_window` | `start_time`, `end_time` | Unix timestamps in seconds, decimal digits only | both parse as `u64`; `start_time < end_time`; neither may be `0` (start) or the `u64::MAX` sentinel (end) |
| `location_based` | `location` | non-empty geofence/region label matched exactly against the transaction `location` | exactly one `location` key |

Common invariants applied to every rule:

1. `rule_type` must be one of the four literals above; anything else is rejected with `UnknownRuleType`.
2. `parameters` must contain exactly the required keys for that type, and no others (`UnexpectedRuleParameter`).
3. All required values must be non-empty and parseable in their documented format; malformed values fail (`InvalidRuleParameter`) instead of being coerced to defaults.
4. `limit > 0` where the rule type uses it (`InvalidRuleLimit`).
5. Duplicate rule types within one transfer are allowed only where the semantics are unambiguous (`category_limit` may appear per category; `location_based` and `time_window` may appear at most once each, else `DuplicateRuleType`).

### 2. Where validation runs

- `create_transfer` validates each submitted rule before any storage write. On any failure the whole creation is rejected atomically; no transfer record, transaction map, or partially validated rule set is written. This preserves the existing atomicity of the entry point.
- Because validation happens at creation and stored rules can only originate from that path, `validate_spending_rules` and the usage update in `spend` operate on rules whose keys are known to exist. The defensive `parameters.get(...)` misses that today cause silent skips become unreachable for stored transfers; they are still handled as hard errors rather than pass-throughs so that any future writer cannot reintroduce the gap.
- `recall_funds`, expiry extension, and any later rule-editing entry point reuse the same validator, so a rule set can never re-enter storage unvalidated.

### 3. Evaluator semantics after validation

- `time_window` parsing loses its `unwrap_or` fallbacks: a stored `start_time`/`end_time` is parsed with `?`-style error propagation, since schema validation has already guaranteed decimal-digit `u64` values. Malformed values can no longer silently widen the window to `[0, u64::MAX]`.
- `merchant_whitelist` reads its validated `merchants` key and checks membership of the spending `merchant_id`; the current "assume all merchants are allowed" placeholder is removed for stored rules because the schema guarantees the key set is present. A whitelist with the spending merchant absent rejects the transaction with `MerchantNotWhitelisted`.
- Unknown `rule_type` arms are removed from evaluation: the `_ => {}` catch-all becomes an explicit error for any value that somehow reaches evaluation, so the silent-skip class of bug cannot regress unnoticed.
- Rejection reasons remain populated on the stored `Transaction` record so operators can distinguish "rule blocked" from other failure modes.

### 4. Compatibility and migration

- The wire/storage shape of `SpendingRule` (`rule_type`, `parameters`, `limit`, `current_usage`) is unchanged, so existing SDK callers and stored transfers keep their layout. The change is a tightening of accepted inputs, not a serialization change.
- Transfers created before this change may still hold legacy rules. `get_transfer` continues to return them unmodified; evaluation of a legacy rule that fails the schema treats the rule as malformed and fails closed for that transfer's spending rather than silently ignoring the rule, and the failure reason names the offending rule type and key so the creator can reissue the transfer with a corrected rule set. No legacy rule is retroactively mutated.
- SDK guidance: clients building `SpendingRule` values should construct parameters exactly per the table above; the documented mapping (for example `time_window` from millisecond epoch inputs converted to seconds) is part of this contract.

### 5. Test plan

Contract tests in the `cash_transfer` suite cover:

- Valid creation with one rule of each of the four types, including a multi-entry `merchant_whitelist`.
- Rejection of an unknown `rule_type` literal, with no transfer stored afterwards.
- Rejection of each required-key miss per type (`category` missing, `location` missing, `start_time`/`end_time` missing, `merchants` missing).
- Rejection of unexpected extra parameter keys.
- Rejection of non-numeric `time_window` values and of `start_time >= end_time`; confirmation that neither expands the window to the previous `0`/`u64::MAX` defaults.
- Rejection of zero/empty `limit` and empty `category`/`location` values.
- Duplicate single-instance rule types (`time_window`, `location_based`) rejected; per-category `category_limit` duplicates accepted.
- Behavior tests after the change: a validated `category_limit` blocks spend past its limit and tracks usage; a validated `location_based` rule blocks a mismatched location; a validated `time_window` blocks spends outside the window; a validated `merchant_whitelist` blocks a non-listed merchant.
- Legacy-rule compatibility: a stored pre-change malformed rule fails closed with a named reason rather than being skipped.

## Out of scope

- Distinguishing spend failure modes beyond rule rejection, usage accounting across rule types, and expiry/extension policy changes are tracked by #140, #141, #142, #143, #144, and #145 and are not altered here.
