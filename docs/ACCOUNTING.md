---
status: living
verified: 2026-12-29
---

# Accounting & Envelope Specification (`byok-budget`)

*Status: locked specification for M1 implementation (written in M0). All amounts are integer minor units (`i64` cents). Every equation in this document was cross-checked numerically by a reference model.*

This document is the single source of truth for account balances, credit-card liability tracking, envelope `Available`, `To Budget` / `Ready to Assign` (RTA), rollovers, overspending policies, holds, refunds, transfers, splits, and reconciliation. M1 implements these formulas as pure Rust functions over SQLite rows and tests them against the golden scenarios below.

---

## 1. Money representation & sign convention

### 1.1 Integer minor units
- All persisted monetary amounts are **signed integer minor units** (`i64`, cents for 2-decimal currencies like USD/EUR). Never use `f64`/`float` for amounts, sums, or comparisons.
- Decimal-to-minor conversion at external boundaries (Plaid, CSV) uses exact decimal parsing (`rust_decimal`) rounded **half-up** to the nearest minor unit: `cents = (decimal * 100).round_dp(0)` with `RoundingStrategy::MidpointAwayFromZero` (for positive magnitudes equivalent to half-up). Sign negation is applied separately after rounding.

### 1.2 Account balance sign convention (asset-positive)
For every account type, a transaction leg's `amount_minor` follows one rule:

> **`amount_minor` is the signed change to the account's own balance: positive increases balance, negative decreases balance.**

Applied to credit cards (locked convention — asset-positive liability balance):
- A `credit_card` account's balance is **negative when the cardholder owes money** and **positive when the card has a credit (overpaid) balance**.
- Credit-card **purchase**: `amount_minor < 0` (e.g. `-$60.00` -> `-6000`). Card balance becomes more negative (debt increases by 6000).
- Credit-card **refund / return**: `amount_minor > 0` (e.g. `+$15.00` -> `+1500`). Card balance increases toward zero (debt decreases by 1500).
- Credit-card **payment into card**: transfer leg on the card is positive `+P`, matching negative cash leg `-P` from checking.

Derived quantities:
```
CC_Debt(k) = max(0, -AccountBalance(k))        -- dollars owed to card issuer, >= 0
CC_Credit(k) = max(0, AccountBalance(k))       -- overpaid credit on card, >= 0
```
For cash accounts (`checking`, `savings`, `cash`, `other_asset`), positive balance is money in the account; a negative cash balance is an overdrawn account and is treated as real money being negative in `Cash(M)` (§4).

### 1.3 Plaid sign boundary
Plaid reports `amount > 0` for money **leaving** an account and `amount < 0` for money **entering** it (including credit-card accounts, where a purchase is positive in Plaid). Adapter conversion:

```
internal_amount_minor = -(plaid_decimal_amount * 100).round_to_cent_half_away_from_zero()
```

Mandatory adapter unit cases:
| Plaid `amount` | Account context | Internal `amount_minor` | Meaning |
|---|---|---|---|
| `10.00` | Checking debit | `-1000` | $10.00 left checking |
| `-25.00` | Checking deposit | `+2500` | $25.00 entered checking |
| `10.00` | Credit card purchase | `-1000` | Card balance `-1000` (debt +1000), category activity `-1000`, CC payment funding `+1000` |
| `-25.00` | Credit card payment credit from external bank | `+2500` | Card balance `+2500` (debt -2500) |

Plaid transfer legs synced separately (`checking` leg and `credit_card` leg arriving on their own sync cycles) are paired in Rust into a linked `transfer_pair_id` before being classified as a credit-card payment (§6.2); until paired, an unmatched positive leg on a CC is not double-counted as both spending refund and payment. M1 pairing rule: match opposite-sign legs within a 5-day window with equal magnitude, or allow manual link; CC payment classification requires `transfer_pair_id` set and both legs linked.

---

## 2. Accounts, categories, and transaction leg model

### 2.1 Accounts and `include_in_budget`
Account types (per `IMPLEMENTATION_PLAN.md` §4): `checking`, `savings`, `cash`, `credit_card`, `loan`, `other_asset`.

- **On-budget cash accounts**: `include_in_budget = 1` and `type IN ('checking', 'savings', 'cash', 'other_asset')`. Their balances sum to `Cash(M)`.
- **On-budget credit card accounts**: `include_in_budget = 1` and `type = 'credit_card'`. Each has exactly one linked **credit-card payment category** `p_k` (see §2.2).
- **Off-budget accounts**: `include_in_budget = 0` (all `loan` accounts in v1, and any asset/credit account the user excludes). Their balances are never included in `Cash(M)` or envelope activity; transfers between on-budget and off-budget accounts are governed by §6.3.

### 2.2 Categories
`categories` flags:
- **Income category**: `is_income = 1`, `is_credit_card_payment = 0`. Only permitted on **cash** account legs (never on credit-card legs or splits). Budgets have at least one income category (seeded default: `"Ready to Assign"` / `is_income = 1`).
- **Expense category**: `is_income = 0`, `is_credit_card_payment = 0`. Used for normal spending and refunds/reimbursements. Each budget also has one built-in `"Uncategorized"` expense category used by the Rust write path whenever a non-transfer on-budget transaction or split is left uncategorized by the user (including Plaid imports with no rule or user PFC mapping, which also carry `review_status = "needs_review"`). It is system-managed and cannot be renamed, moved, archived, or deleted.
- **Credit-card payment category**: `is_income = 0`, `is_credit_card_payment = 1`. System-managed per on-budget CC account. Cannot be assigned directly by the user to non-transfer transactions or splits (the payment envelope's activity comes from CC spending and payment transfers via §4.2).

**M1 schema deltas on top of `IMPLEMENTATION_PLAN.md` §4 (explicitly specified here so M1 migration is unambiguous):**
1. `categories` adds nullable column `account_id TEXT REFERENCES accounts(id)` — set iff `is_credit_card_payment = 1` (the CC account this payment envelope pays). Partial unique index `CREATE UNIQUE INDEX one_cc_payment_cat_per_acct ON categories(account_id) WHERE is_credit_card_payment = 1`. Rust also enforces `NOT (is_income = 1 AND is_credit_card_payment = 1)`.
2. `transactions` adds `is_opening_balance INTEGER NOT NULL DEFAULT 0` — marks the single opening-balance transaction created for an account at account creation (`posted_date = starting_balance_date`, `amount_minor = starting_balance_minor`).
   - Cash opening transaction: `is_opening_balance = 1`; if `starting_balance_minor >= 0`, `category_id` = default income category (`is_income = 1`), else `category_id` = Uncategorized expense category.
   - CC opening transaction: `is_opening_balance = 1`, `category_id = NULL` (pre-existing card debt is funded into the payment envelope via `budgeted` on `p_k`, not automatic envelope activity — see §5.1).
   - `accounts.starting_balance_minor` is stored for reference/export, and `AccountBalance` (§3) is computed purely by summing non-tombstoned, non-pending transaction `amount_minor` (which already includes the opening transaction row) — never add `starting_balance_minor` a second time.

### 2.3 Non-tombstoned, posted transactions and month membership
A transaction row participates in budget math iff:
- `source_deleted_at IS NULL` (not a Plaid removal tombstone), AND
- `pending = 0` (Plaid pending authorizations are shown in the UI as Pending and excluded until posted into a non-pending row), AND
- `posted_date` (`YYYY-MM-DD` ISO string) lies within month `M` (`posted_date` between `M-01` and the last calendar day of `M`, inclusive) for **flow** quantities (activity, income), or `posted_date <= last_day(M)` for **balance** quantities.

### 2.4 Splits and the split sum invariant
For a non-transfer transaction `t`:
- Either (`t` has zero rows in `transaction_splits` AND `t.category_id IS NOT NULL`),
- Or (`t` has `n >= 1` split rows AND `t.category_id IS NULL` AND `SUM(s.amount_minor) = t.amount_minor`).

Additional rules:
- Every split row has `category_id IS NOT NULL` and non-NULL (Rust normalizes user-omitted split category to Uncategorized expense category).
- Split categories must not be income categories on credit-card accounts (§2.2).
- Splits inherit `account_id`, `posted_date`, and tombstone/pending flags from parent `t`. Each split row `(s.category_id, s.amount_minor)` is an **attribution** of `s.amount_minor` to category `s.category_id` on account `t.account_id` in month of `posted_date`. An unsplit transaction is exactly one attribution `(t.category_id, t.amount_minor)` on `(t.account_id, month(posted_date))`.
- Transfers have `t.category_id IS NULL` and **no** splits (`transaction_splits` empty) — transfer legs are never split-categorized.

Let `A(M, account_kind, c)` denote the sum of `amount_minor` over all attributions in month `M` to non-income category `c` on accounts matching `account_kind` (`cash` = on-budget cash accounts, `cc` = on-budget CC accounts). Let `CCSpend(M, k)` = `A(M, cc_k, expense)` summed over all expense categories `c` — equivalently the sum of `amount_minor` over all expense attributions (unsplit or split) in month `M` on CC account `k`:

```
CCSpend(M, k) = Σ expense attributions on CC account k in month M of amount_minor
```
(For a CC purchase of `-6000`, `CCSpend` includes `-6000`; for a CC return of `+1500`, `CCSpend` includes `+1500`. Because every non-transfer, non-opening CC leg in v1 is expense-categorized, no CC leg is unaccounted for.)

---

## 3. Account balances and Cash

```
AccountBalance(a, M) = Σ amount_minor over all non-tombstoned, non-pending transactions t
                       on account a with t.posted_date <= last_day(M)
```
Note `AccountBalance` sums the account's transaction rows (including its opening-balance transaction). Transfers between accounts naturally move balances between accounts because each leg is a transaction on its own account.

```
Cash(M)    = Σ_{a ∈ on-budget cash accounts} AccountBalance(a, M)
CCBal(M, k) = AccountBalance(k, M)                  -- negative when debt owed
Debt(M, k) = max(0, -CCBal(M, k))
NetWorth(M) = Cash(M) + Σ_{k ∈ on-budget CC accounts} CCBal(M, k)
```
`NetWorth(M)` changes **only** through non-transfer income/expense events (plus off-budget transfers, which exchange on-budget cash for off-budget net worth); on-budget transfers (cash-to-cash and credit-card payments) change `Cash` and `CCBal` in equal-and-opposite ways and leave `NetWorth` unchanged.

---

## 4. Envelope equations (exact)

Notation:
- Month `M` is identified by `"YYYY-MM"`. `M-1` is the immediately preceding calendar month (December wraps to prior year). `M+1` is the next calendar month.
- `epoch_month` of a budget = month of the earliest account `starting_balance_date` among on-budget accounts (or user-selected first month). Months are evaluated sequentially from `epoch_month` (`M0`) forward so month-to-month state (`RTA(M-1)`, `Available(M-1, c)`, `Held(M-1)`) is well-defined. For `M = M0`, define `RTA(M0 - 1) = 0`, `Available(M0 - 1, c) = 0` for all `c`, and `Held(M0 - 1) = 0`.
- Non-income categories `c` are all categories with `is_income = 0` (expense categories **and** credit-card payment categories `p_k`).

### 4.1 Income inflow to RTA: `CashIn(M)`
```
CashIn(M) = Σ amount_minor over all attributions in month M on on-budget CASH accounts
            to categories with is_income = 1
```
(In practice these are non-split transactions or splits with income `category_id` — note splits to income categories on cash accounts are allowed and counted here, and income transactions have `is_income = 1` categories only on cash accounts.) Paycheck `+300000` -> `CashIn += 300000`. An income-category reversal (rare clawback) with negative `amount_minor` subtracts from `CashIn`.

### 4.2 Category activity
For an **expense category** `c` (`is_income = 0`, `is_credit_card_payment = 0`):
```
activity(M, c) = A(M, cash, c) + A(M, cc, c)
```
- Cash spending `-1200` gives `-1200` activity; cash refund `+2000` gives `+2000` activity.
- CC purchase `-6000` gives `-6000` activity on `c` (reduces `c`'s Available by 6000 even though no cash left checking yet).

For a **credit-card payment category** `p_k` linked to CC account `k`:
```
CCPayOut(M, k) = Σ P over linked payment transfers in month M from on-budget cash to CC k
                 (cash leg amount = -P with category_id NULL; CC leg amount = +P with category_id NULL, kind payment)

activity(M, p_k) = -CCSpend(M, k) - CCPayOut(M, k)
```
Verification of signs:
- Net CC purchases/refunds `CCSpend = -9000` -> funding term `-CCSpend = +9000` flows into `p_k` Available (cash is now earmarked to pay the card).
- A refund on the card of `+1500` increases `CCSpend` by `+1500`, reducing `-CCSpend` by 1500 -> `1500` moves out of `p_k` back into the refunded expense envelope.
- Paying the card with `P = 18000` (`CCPayOut = 18000`) moves `-18000` out of `p_k` Available — the cash has now left `Cash` and gone to the card issuer.

### 4.3 Budgeted allocations and budget-month holds
- `budgeted(M, c)` = net `budget_allocations.budgeted_minor` for `(budget_month_id(M), c)` (0 if no row). Changing budgeted amounts (including negative values from Move Money between envelopes) changes `budget_allocations.budgeted_minor` inside a SQLite transaction.
- `TotalBudgeted(M) = Σ_{c: is_income=0} budgeted(M, c)`. Moving `X` from envelope A to envelope B does `budgeted(A) -= X`, `budgeted(B) += X`, so `TotalBudgeted` and `RTA` are unchanged.

**Hold for next month (`Held(M)`):**
`budget_months.income_held_minor` stores the **running held-reserve balance** at month `M` (`Held(M) >= 0`, integer cents):
- Holding `H` from month M's RTA sets `Held(M) = Held_prev_in_month(M) + H` (and `Held(M)` rolls forward unchanged into subsequent months if the user takes no further hold/release action: `Held(M)` defaults to prior month's ending held reserve when a new month row is materialized).
- Releasing `R` from hold reduces `Held(M)` by `R` and immediately increases month M's `RTA(M)` by `R` (via the `Held(M-1) - Held(M)` term below). Rust enforces `0 <= R` and that `Held(M)` never goes below 0, and that releases/holds never drive `RTA(M) < 0` (use the RTA floor check in §7).

### 4.4 Carryover, overspend deduction, and `Available`
Budget setting `overspending_policy` is stored in `budgets.settings_json` (`{"overspendingPolicy": "subtract-from-next-month-to-budget" | "rollover-negative"}`), default **`"subtract-from-next-month-to-budget"`**.

Let `c` range over all non-income categories (expense + CC payment categories).

**Policy A — `subtract-from-next-month-to-budget` (default):**
```
carry_in(M, c)              = max(0, Available(M-1, c))
prior_overspend_deduction(M)= Σ_{c: is_income=0} max(0, -Available(M-1, c))
```
At month rollover, positive leftovers carry into `M`; negative balances from month `M-1` do **not** carry into `M` — instead their total is subtracted from `M`'s RTA (`prior_overspend_deduction(M)`). During month `M` itself, a category's `Available(M, c)` may go negative from spending and is displayed red; it is settled in `M+1` by this deduction (unless the user covers it earlier with a budgeted edit / Move Money in `M`).

**Policy B — `rollover-negative`:**
```
carry_in(M, c)              = Available(M-1, c)     -- signed (negative carries)
prior_overspend_deduction(M)= 0
```
Negative balances carry forward into `M` in the envelope itself and reduce nothing from RTA automatically; the envelope remains negative until user allocations or future positive activity (refunds) bring it back to ≥ 0.

**Unified `Available` equation (both policies):**
```
Available(M, c) = carry_in(M, c) + budgeted(M, c) + activity(M, c)
```

### 4.5 Ready to Assign / To Budget (`RTA(M)`)
```
RTA(M) = RTA(M-1) + CashIn(M) - TotalBudgeted(M) - prior_overspend_deduction(M) + (Held(M-1) - Held(M))
```
(For `M = M0`, substitute `RTA(M0-1) = 0` and `Held(M0-1) = 0`.)

`RTA` is surfaced in the UI as **Ready to Assign** (same quantity as To Budget). Negative `RTA` is displayed as a warning state; the Rust write-time allocation floor check (§7) prevents user allocations from pushing `RTA` negative, while negative `RTA` can only arise transiently from negative `CashIn` reversals (which surface a banner prompting the user to unassign budgeted funds).

### 4.6 Master conservation identity (must hold in every golden and property test)
For every month `M >= M0`, every budget, and both overspending policies:
```
RTA(M) + (Σ_{c: is_income=0} Available(M, c)) + Held(M) == Cash(M)
```
Why this holds:
- Total cash changes in `M` are exactly `ΔCash(M) = CashIn(M) + Σ_c A(M, cash, c) - Σ_k CCPayOut(M, k)` (cash-to-cash transfer legs net to 0 on `Cash`; off-budget transfer cash legs carry expense or income categories so they appear in `Σ_c A(M, cash, c)` or `CashIn(M)`).
- Summing `Available` deltas telescopes `carry_in` against `Available(M-1, c)` plus `prior_overspend_deduction` (since `max(0, x) + max(0, -x) = x`).
- `Σ_c activity(M, c)` over non-income categories simplifies to `Σ_c A(M, cash, c) - Σ_k CCPayOut(M, k)` because `CCSpend_total(M)` in expense activity cancels `-CCSpend_total(M)` in CC payment activity.

### 4.7 Credit card payment funding check
If a CC account has opening debt `0` (or its entire opening debt `max(0, -opening_balance)` was budgeted into `p_k` via `budgeted` and no payment category has ever been overspent negative), then for every month `M`:
```
Available(M, p_k) == Debt(M, k)     (exact cents)
```
When the user budgets less than pre-existing opening debt into `p_k`, `Available(M, p_k)` equals the **reserved cash for payment**, which is `Debt(M, k)` minus the unbudgeted portion of opening debt. Partial card payments reduce `CCPayOut` and `Available(M, p_k)` by `P` and reduce `Debt` by `P` equally, preserving this equality.

---

## 5. Worked edge cases

### 5.1 Pre-existing credit card debt
If a CC account is created with `starting_balance_minor = -50000` (user owes $500.00):
1. Opening leg: `amount_minor = -50000`, `is_opening_balance = 1`, `category_id = NULL`, on CC account `k`.
2. Envelope effect: none (`category_id IS NULL` and `is_opening_balance = 1` -> excluded from `CCSpend` and from expense `activity`). `Cash` is unchanged (account is CC, not cash). Master identity holds.
3. Funding existing debt: the user assigns `budgeted(M, p_k)` from RTA (recommended onboarding prompt offers to budget `min(AvailableRTA, max(0, -opening_balance))` so the statement balance is covered). Once budgeted, that cash is reserved in `p_k` Available for paying down old debt.

### 5.2 Credit balance on a credit card (overpayment)
If a payment `P` exceeds `Debt` (or exceeds `Available(M, p_k)`), the formulas apply unchanged: card balance `CCBal` can become positive (`Debt = max(0, -CCBal) = 0`), and `p_k` Available is reduced by `P` (it becomes negative if `P` exceeded reserved `p_k` funds and is then handled by the active overspending policy just like any other envelope overspend — Policy A deducts the shortfall from next month's RTA, Policy B carries `p_k` negative). This is intentional and preserves the master identity exactly.

### 5.3 CC spending when envelope Available is insufficient
Suppose `GROC` Available before a purchase is 1000, and the user charges `-3000` on a CC to `GROC`:
- `GROC` Available becomes `1000 - 3000 = -2000` (overspent on credit).
- `p_k` CC payment activity still receives the full `-CCSpend = +3000` funding — the card debt increased by 3000 so `p_k` reserves cash for the full debt incurred.
- Master identity holds: `GROC` is down 2000 while `p_k` is up net +2000 relative to funding the extra charge without dipping into its prior balance; `RTA` is not touched during month `M`.
- Under Policy A, the negative `-2000` on `GROC` is subtracted from `M+1`'s RTA and `GROC` starts `M+1` with carryover 0. Under Policy B, `GROC` carries `-2000` into `M+1`. (In both cases the CC debt itself remains funded in `p_k` — the trade-off is between future cash to budget vs. showing the envelope deficit.)

---

## 6. Transfers (on-budget vs. off-budget)

Every transfer between two accounts is stored as **two linked legs** sharing a `transfer_pair_id` (`+amount` on receiving leg, `-amount` on sending leg, equal magnitude `P`, opposite signs, `t.category_id IS NULL`, no splits). The following four transfer classes exhaustively partition transfers in v1:

### 6.1 On-budget cash ↔ on-budget cash
Example: Checking -> Savings `P = 10000`: checking leg `-10000` (`category_id = NULL`), savings leg `+10000` (`category_id = NULL`).
- `Cash` total unchanged; `CashIn` unchanged; category `activity` unchanged; `RTA` and `Available` unchanged.

### 6.2 On-budget cash -> on-budget credit card (credit card payment)
Example: Checking -> Visa `P = 18000`: checking leg `-18000` (`category_id = NULL`, `transfer_pair_id` set), Visa leg `+18000` (`category_id = NULL`, `transfer_pair_id` set).
- Cash decreases by `P`; CC balance increases by `P` (debt decreases by `P`).
- Category `activity` on expense envelopes is unchanged (`category_id` NULL).
- `CCPayOut(M, k)` includes `P` -> `activity(M, p_k)` decreases by `P` and `Available(M, p_k)` decreases by `P`.
- `CashIn` unchanged; `RTA` unchanged. Master identity holds because `Cash` and `Available(p_k)` both fell by `P`.

### 6.3 On-budget cash ↔ off-budget account
Transfers with an off-budget endpoint **require a category on the on-budget cash leg** (enforced in Rust; off-budget leg has `category_id = NULL`):
- On-budget leg categorized to an **income category** (`is_income = 1`, only permitted if on-budget leg `amount_minor`... allowed for positive external inflows; a negative income leg reduces `CashIn`): its `amount_minor` enters `CashIn` and `Cash`. Used when moving external money into the budget as new budgetable cash.
- On-budget leg categorized to an **expense category** (`is_income = 0`, `is_credit_card_payment = 0`): its signed `amount_minor` enters `A(M, cash, c)` (`activity(M, c)`) and `Cash`. Negative amount (money sent out to an off-budget account, e.g. paying an off-budget loan principal or transferring to an external wallet) reduces that envelope's Available and reduces `Cash`; positive amount (money returned from an off-budget account and not treated as new income) increases that envelope's Available and increases `Cash`. In both cases master identity holds.

### 6.4 Disallowed transfer classes in v1
- **CC -> any account transfer** (cash advances / balance transfers out of a credit card) and **CC ↔ CC transfers**: disallowed in v1 to keep payment-envelope math exact. Model a cash advance as a negative CC purchase transaction (`amount_minor < 0`, expense category) plus a separate positive deposit on the receiving cash account (if not a linked bank transfer), or off-budget categorization as appropriate. Documented for users in UI helper text.

---

## 7. Write-time validation invariants (Rust enforces inside SQLite transactions)

1. **Allocation floor check**: after any user budget-allocation edit (set budgeted or Move Money), for every affected non-income category `c`, let `Avail_before` and `Avail_after` be computed for the candidate month state. Require:
   ```
   Avail_after(M, c) >= min(0, Avail_before(M, c))
   ```
   And require `RTA_after(M) >= min(0, RTA_before(M))` unless the edit is a pure Move Money that leaves `TotalBudgeted` unchanged (in which case `RTA` is unchanged automatically). Equivalently for single-envelope set-budgeted: setting budgeted cannot push `RTA` negative or reduce `Available` below 0 (and cannot deepen an already-negative `Available`). Move Money conserves `TotalBudgeted` to the cent: `Σ moves_out = Σ moves_in`.
2. **Uncategorized normalization**: non-transfer on-budget transactions with `category_id IS NULL` and zero splits are assigned the budget's Uncategorized expense category before insert. Transfers (`transfer_pair_id IS NOT NULL` or explicit transfer command) never get Uncategorized; off-budget-linked cash legs must supply a valid category.
3. **Direction & flag rules**: income categories forbidden on CC accounts; CC payment categories forbidden as explicit non-transfer/split `category_id`; `is_income` and `is_credit_card_payment` mutually exclusive; non-transfer on-budget transaction with splits must satisfy `SUM(splits.amount_minor) = t.amount_minor` and `t.category_id IS NULL`.
4. **Overspend setting change**: changing a budget's `overspending_policy` takes effect starting on the first day of the current month (recomputes carryover from `M-1` using the new policy; prior months' persisted snapshots remain unchanged). To avoid mid-month policy ambiguity, Rust applies a policy change prospectively from `M+1` (stores `pendingOverspendingPolicy` applied on month rollover). Deterministic choice for M1: apply on first day of next month `M+1` so historical closed month results never shift under user feet.
5. **Immutability / Undo**: every mutation (allocation, transaction, split, transfer, reconciliation adjustment) writes an inverse patch to `change_batches` in the same transaction. Month summaries and envelope balances are computed on demand from source ledger rows (`compute_series_range_tx`); no redundant SQL cache tables are maintained. (Legacy `budget_month_*_cache` tables were removed in migration 0007.)

---

## 8. Refunds and reimbursements

### 8.1 Merchant refund / return
- **Refund to credit card** (`amount_minor > 0` on CC, categorized to original expense category `c`): increases `c` `activity` by `+R` and increases `CCSpend` by `+R` (so `-CCSpend` decreases `p_k` funding by `R`). Net effect: `R` of reserved cash moves from `p_k` back to envelope `c`; card debt drops by `R`.
- **Refund to cash account** (`amount_minor > 0` on checking/cash/savings, categorized to original expense category `c`): increases `activity(M, c)` and `Cash` by `+R`; `CashIn` unchanged, so `RTA` unchanged — the cash stays in envelope `c`.
- **Timing cross-month refunds**:
  - Under Policy A, if envelope `c` had positive leftover in `M`, carryover into `M+1` included that leftover and the refund `+R` in `M+1` credits `M+1` activity directly.
  - If the user prefers a specific cash refund to be fresh RTA money rather than envelope restoration, the user can manually recategorize it to an income category (explicit user override only; never automatic).

### 8.2 Reimbursements (e.g., work expenses reimbursed later)
Default treatment: track reimbursable out-of-pocket spending in a dedicated expense category (e.g., `"Reimbursable"`). Both the outlay (negative `amount_minor` on cash or CC) and the reimbursement deposit (positive `amount_minor` on cash, categorized to `"Reimbursable"`, **not** income) hit `activity` of the same envelope `c` and cancel to zero net when settled.
- If a reimbursement is on a **credit card**, `CCSpend` rises by `+R` (reducing card debt) and `p_k` funding drops by `R` — exactly like any return.
- Under Policy A, if the reimbursable category ends month `M` negative, `M+1` RTA absorbs the deficit via `prior_overspend_deduction` and the later reimbursement arrives as positive envelope Available in `M+1`; users can Move Money that Available back to another envelope or to cover other spending. For pure reimbursement tracking where timing shouldn't hit RTA, users may switch those envelopes' behavior via Policy B (`rollover-negative`) — documented behavior, not a special-case formula.

---

## 9. Reconciliation

Fields on `transactions`: `is_cleared` (0/1), `is_reconciled` (0/1). Invariant: `is_reconciled = 1` implies `is_cleared = 1` (enforced in Rust and by `CHECK (is_reconciled = 0 OR is_cleared = 1)` in M1 DDL).

1. **Working (non-pending) balance** of account `a` up to date `D` is `AccountBalance` restricted to `posted_date <= D` (cleared and uncleared posted rows, `pending = 0`). Budget month math (§4) uses all posted non-tombstoned rows regardless of cleared state — uncleared posted transactions still consume envelope Available (cash is earmarked even before bank settlement).
2. **Cleared balance** as of statement date `D`:
   ```
   ClearedBalance(a, D) = Σ amount_minor of non-tombstoned, non-pending transactions on a
                          with posted_date <= D AND is_cleared = 1
   ```
3. **Statement target**: user enters bank statement ending balance as a signed value `S` in the account's own balance convention (for a credit card statement showing "Amount Due $450.00", `S = -45000` — UI prompts clearly and converts owed-positive input into negative balance automatically).
4. **Discrepancy**: `Δ = S - ClearedBalance(a, D)`. `Δ` is shown live as the user toggles cleared flags. If `Δ != 0` and user confirms finish, Rust inserts a single **Reconciliation Adjustment** transaction on account `a` (`posted_date = D`, `amount_minor = Δ`, `payee = "Reconciliation Adjustment"`, `is_cleared = 1`, `is_reconciled = 1`) categorized to Uncategorized expense category (if `Δ` negative) or Uncategorized/Adjustment handling: to keep formula purity without special-casing income flags, if `Δ < 0` category = Uncategorized expense category; if `Δ > 0` category = default income category (adds to `CashIn` when `D` month computed — master identity still holds for both since both income and expense cash legs change `Cash` consistently). User can recategorize adjustment afterward with Undo support.
5. **Lock**: on finish, all non-tombstoned, non-pending transactions on account `a` with `posted_date <= D` get `is_cleared = 1` and `is_reconciled = 1` atomically with the adjustment insert and `change_batches` inverse entry. Reconciled rows reject edits to `amount_minor`, `posted_date`, `account_id`, or deletion unless user explicitly runs `unreconcile` (logged in `change_batches`).
6. **Plaid balance comparison**: `accounts.plaid_balance_current_minor` is never used to force balance equality; it only drives an informational banner comparing latest bank balance vs. local cleared/working balance.

---

## 10. Golden scenarios (exact cents — M1 must pass all of these as unit tests)

Conventions used below:
- Budget currency USD (`amount_minor` in cents). Categories: `INC` (`is_income = 1`), `GROC` (Groceries expense), `DINE` (Dining expense), `CCPAY` (`p_k` for CC account `cc` with `is_credit_card_payment = 1`).
- Accounts: `chk` (checking, on-budget), `sav` (savings, on-budget), `cc` (credit card, on-budget).
- Opening balances are materialized as opening transactions on `posted_date` (cash opening to `INC` since all here are ≥ 0; CC opening `-20000` has `is_opening_balance = 1` and `category_id = NULL`).
- Every table below lists, for non-income categories `GROC`, `DINE`, `CCPAY`: `carry_in + budgeted + activity = Available`, and lists `CashIn`, `TotalBudgeted`, `prior_overspend_deduction` (`DED`), `Held`, `RTA`, and `Cash` (all in cents). Every row satisfies `RTA + sum(Available) + Held = Cash`.

### Example 1 — Income, allocations, cash spending, positive carryover (Policy A)
Opening on `2027-01-01`: checking `+200000` to `INC`.
Events:
- `2027-01-15`: paycheck `+350000` (`INC`, `chk`); groceries `-12000` (`GROC`, `chk`); dining `-4000` (`DINE`, `chk`).
- January allocations: `GROC 40000`, `DINE 15000`, `CCPAY 0`.
- `2027-02-01`: paycheck `+350000` (`INC`, `chk`). February allocations: `GROC 20000`, `DINE 10000`, `CCPAY 0`.

| Month | CashIn | TotalBudgeted | DED | Held | RTA | GROC (carry+bud+act=Avail) | DINE | CCPAY | Cash |
|---|---:|---:|---:|---:|---:|---|---|---|---:|
| 2027-01 | 550000 | 55000 | 0 | 0 | 495000 | 0+40000-12000 = **28000** | 0+15000-4000 = **11000** | 0 | 534000 |
| 2027-02 | 350000 | 30000 | 0 | 0 | 815000 | 28000+20000+0 = **48000** | 11000+10000+0 = **21000** | 0 | 884000 |

Checks: Jan `495000 + (28000+11000+0) + 0 = 534000 = Cash`. Feb `815000 + (48000+21000) = 884000 = Cash`.

### Example 2 — Credit card purchases and partial card payment (Policy A)
Opening on `2027-01-01`: checking `+100000` to `INC`; CC opening 0. Month `2027-01`:
- Allocate `GROC 20000`, `DINE 10000`, `CCPAY 0`.
- CC purchase groceries `-6000` (`GROC`, `cc`) and dining `-4000` (`DINE`, `cc`).
- Partial card payment from checking: `P = 7000` (checking leg `-7000`, CC leg `+7000`, `category_id = NULL`, linked `transfer_pair_id`).

Month `2027-01` results:
- `CCSpend = -10000`, `CCPayOut = 7000` -> `CCPAY` activity = `10000 - 7000 = +3000`.
- `CashIn = 100000`, `TotalBudgeted = 30000`, `DED = 0`, `Held = 0` -> `RTA = 0 + 100000 - 30000 = 70000`.
- `Cash = 100000 - 7000 = 93000`. Card balance = `-6000 - 4000 + 7000 = -3000` (`Debt = 3000`).

| Category | carry + budgeted + activity | Available |
|---|---|---:|
| GROC | 0 + 20000 - 6000 | **14000** |
| DINE | 0 + 10000 - 4000 | **6000** |
| CCPAY | 0 + 0 + 3000 | **3000** |

Checks: `RTA + sum(Avail) = 70000 + (14000+6000+3000) = 93000 = Cash`. And `Available(CCPAY) = 3000 = Debt` (unbudgeted opening debt is 0).

### Example 3 — Credit card return and cash refund (refunds restore envelopes, not income) (Policy A)
Opening on `2027-01-01`: checking `+100000` to `INC`; CC opening 0. Month `2027-01`:
- Allocate `GROC 20000` only (`CCPAY budgeted = 0`).
- CC grocery purchase `-6000` (`GROC` on `cc`), then partial return to the same card `+1500` (`GROC` on `cc`).
- Checking grocery purchase `-5000` (`GROC` on `chk`), then merchant refund to checking `+2000` (`GROC` on `chk`).

Month `2027-01` results:
- `A(M, cash, GROC) = -5000 + 2000 = -3000`; `A(M, cc, GROC) = -6000 + 1500 = -4500`.
- `GROC activity = -7500`. `CCSpend = -4500` -> `CCPAY activity = +4500`.
- `Cash = 100000 - 5000 + 2000 = 97000`. Card balance = `-6000 + 1500 = -4500` (`Debt = 4500`).
- `CashIn = 100000` (refunds are **not** income), `TotalBudgeted = 20000`, `RTA = 80000`.

| Category | carry + budgeted + activity | Available |
|---|---|---:|
| GROC | 0 + 20000 - 7500 | **12500** |
| CCPAY | 0 + 0 + 4500 | **4500** |

Checks: `80000 + 12500 + 4500 = 97000 = Cash`; `Available(CCPAY) = 4500 = Debt`.

### Example 4 — Cash overspending under default `subtract-from-next-month-to-budget`
Opening on `2027-01-01`: checking `+50000` to `INC`. CC unused (`CCPAY` always 0).
- January: allocate `DINE 5000`; cash dining purchases total `-8000` (`DINE` on `chk`).
- February: paycheck `+60000` (`INC` on `chk`); allocate `GROC 20000`, `DINE 0`.

| Month | CashIn | TotalBudgeted | DED | Held | RTA | GROC Avail | DINE (carry+bud+act) | DINE Avail | Cash |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|
| 2027-01 | 50000 | 5000 | 0 | 0 | 45000 | 0 | 0+5000-8000 | **-3000** | 42000 |
| 2027-02 | 60000 | 20000 | 3000 | 0 | 82000 | 20000 | 0+0+0 | **0** | 102000 |

Checks: Jan `45000 + (-3000) = 42000 = Cash`. Feb: negative Jan `-3000` resets `DINE` carryover to `0` and deducts `DED = 3000` from Feb RTA (`45000 + 60000 - 20000 - 3000 = 82000`). Identity `82000 + (20000 + 0) = 102000 = Cash`.

### Example 5 — Cash overspending under `rollover-negative`
Identical data to Example 4, but budget `overspendingPolicy = "rollover-negative"` for all months.

| Month | CashIn | TotalBudgeted | DED | Held | RTA | GROC Avail | DINE (carry+bud+act) | DINE Avail | Cash |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|
| 2027-01 | 50000 | 5000 | 0 | 0 | 45000 | 0 | 0+5000-8000 | **-3000** | 42000 |
| 2027-02 | 60000 | 20000 | 0 | 0 | 85000 | 20000 | -3000+0+0 | **-3000** | 102000 |

Checks: Feb RTA = `45000 + 60000 - 20000 - 0 = 85000` (no deduction from RTA). Identity `85000 + (20000 - 3000) = 102000 = Cash`. Compare Example 4 vs 5: RTA differs by exactly the 3000 carry vs. deduction shift (`82000` vs `85000`), and `DINE` Available differs by `3000` (`0` vs `-3000`), while `Cash` is identical (`102000`).

### Example 6 — Full month `M = 2027-03` → `M+1 = 2027-04` rollover with CC purchases, CC refund, cash overspend, partial card payment, holds, and transfers

Opening on `2027-03-01`:
- `chk`: `+200000` (`INC`); `sav`: `+50000` (`INC`); `cc`: `-20000` (`is_opening_balance = 1`, `category_id = NULL` — pre-existing $200.00 card debt).
- All non-income categories are `GROC`, `DINE`, `CCPAY`.

March (`2027-03`) events in order:
1. Paycheck `+300000` on `chk` to `INC`.
2. CC purchase `-12000` on `cc` to `GROC`; later partial CC return `+3000` on `cc` to `GROC`.
3. Cash dining charges on `chk` to `DINE`: `-9000` and `-6500` (total `-15500` against `10000` budgeted).
4. Partial credit card payment of `P = 18000` from `chk` to `cc` (checking leg `-18000` / CC leg `+18000`, both `category_id = NULL`, linked).
5. On-budget transfer `chk -> sav` of `10000` (legs `-10000` on `chk` / `+10000` on `sav`, both `category_id = NULL`).
6. Off-budget inflow: `+15000` from an off-budget external account into `chk`, categorized to income category `INC` on the `chk` leg (off-budget leg `category_id = NULL`).
7. User allocations in `2027-03`: `GROC 30000`, `DINE 10000`, `CCPAY 20000` (budgeting the full pre-existing card debt of `20000`). `TotalBudgeted = 60000`.
8. User sets **Hold for next month** of `40000` in `2027-03` -> `Held(2027-03) = 40000` (and `Held(2027-04)` carries `40000` before April's release below).

March computed components:
- `CCSpend(2027-03) = -12000 + 3000 = -9000`; `CCPayOut(2027-03) = 18000`.
- `CCPAY activity = -(-9000) - 18000 = -9000`.
- `GROC activity`: all GROC activity is on CC (`-12000 + 3000 = -9000`); `DINE activity = -15500` on cash.
- `CashIn(2027-03)`: opening `200000 + 50000` + paycheck `300000` + off-budget inflow `15000` = `565000`. (Transfers `chk->sav` and CC payment have `category_id = NULL` and are excluded from `CashIn`.)
- `Cash(2027-03)` = sum of cash balances (`chk`: `200000 + 300000 - 9000 - 6500 - 18000 - 10000 + 15000 = 471500`; `sav`: `50000 + 10000 = 60000`) = **`531500`**.
- CC balance `CCBal` = `-20000 - 12000 + 3000 + 18000 = -11000` (`Debt = 11000`).
- `RTA(2027-03)` = `0 + 565000 - 60000 - 0 + (0 - 40000) = 465000`.

April (`2027-04`) events:
1. Paycheck `+300000` on `chk` to `INC` (`CashIn = 300000`).
2. CC purchase `-5000` on `cc` to `GROC`; partial CC payment `P = 6000` from `chk` to `cc` (`chk` leg `-6000`, `cc` leg `+6000`, `category_id = NULL`).
3. April allocations: `GROC 40000`, `DINE 0`, `CCPAY 0` (`TotalBudgeted = 40000`).
4. User releases `15000` from hold in April -> `Held(2027-04) = 40000 - 15000 = 25000` (releasing `15000` adds `+15000` into April RTA via `Held(2027-03) - Held(2027-04) = 40000 - 25000 = 15000`).
- April `CCSpend = -5000`, `CCPayOut = 6000` -> `CCPAY` activity = `5000 - 6000 = -1000`.
- `Cash(2027-04) = 531500 + 300000 - 6000 = 825500`; `CCBal` = `-11000 - 5000 + 6000 = -10000` (`Debt = 10000`).

#### Under Policy A (`subtract-from-next-month-to-budget`, default):

| Month | CashIn | TotalBudgeted | DED | Held | RTA | GROC (carry+bud+act=Avail) | DINE (carry+bud+act=Avail) | CCPAY (carry+bud+act=Avail) | Cash |
|---|---:|---:|---:|---:|---:|---|---|---|---:|
| 2027-03 | 565000 | 60000 | 0 | 40000 | 465000 | 0+30000-9000 = **21000** | 0+10000-15500 = **-5500** | 0+20000-9000 = **11000** | 531500 |
| 2027-04 | 300000 | 40000 | 5500 | 25000 | 734500 | 21000+40000-5000 = **56000** | 0+0+0 = **0** | 11000+0-1000 = **10000** | 825500 |

Checks:
- March: `465000 + (21000 - 5500 + 11000) + 40000 = 531500 = Cash`. `Available(CCPAY) = 11000 = Debt`.
- April: `DED = max(0, -(-5500)) = 5500` (March `DINE` overspend), `carry(DINE) = 0`. `RTA = 465000 + 300000 - 40000 - 5500 + 15000 = 734500`. Identity: `734500 + (56000 + 0 + 10000) + 25000 = 825500 = Cash`. And `Available(CCPAY) = 10000 = Debt(2027-04)`.

#### Under Policy B (`rollover-negative`) with identical events and allocations:

| Month | CashIn | TotalBudgeted | DED | Held | RTA | GROC Avail | DINE (carry+bud+act=Avail) | CCPAY Avail | Cash |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|
| 2027-03 | 565000 | 60000 | 0 | 40000 | 465000 | 21000 | 0+10000-15500 = **-5500** | 11000 | 531500 |
| 2027-04 | 300000 | 40000 | 0 | 25000 | 740000 | 56000 | -5500+0+0 = **-5500** | 10000 | 825500 |

Checks: April RTA = `465000 + 300000 - 40000 - 0 + 15000 = 740000` (`5500` higher than Policy A because nothing was deducted from RTA). Identity: `740000 + (56000 - 5500 + 10000) + 25000 = 825500 = Cash`.

---

## 11. Property-test invariants for computed month series

M1 property tests (`proptest`) over randomized sequences of 10,000+ operations (paychecks, refunds, cash & CC spend, partial/over-payments, off-budget transfers categorized per §6.3, Move Money respecting §7, holds/releases, policy selection fixed per scenario) must assert after every operation:
1. Master identity `RTA(M) + Σ_c Available(M, c) + Held(M) == Cash(M)` for all evaluated months `M` (checked against independently summed account balances).
2. Split sum invariant `SUM(splits.amount_minor) == t.amount_minor` and `t.category_id IS NULL` whenever splits exist; transfers have zero splits and NULL `category_id`.
3. `Available(M, c)` changes from an on-budget cash↔cash transfer by exactly `0`, and `RTA(M)` changes from it by `0`.
4. `TotalBudgeted` (and hence `RTA` from allocations) changes by `0` under Move Money between non-income categories.
5. Soft-delete reversal and Undo restore prior computed month series exactly (equal integers for `RTA`, `Available`, `Held`, and per-category figures).
