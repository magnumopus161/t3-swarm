# Mathematical Reliability Engine (`06-mathematical-reliability-engine.md`)

> Pure-Rust statistical verification, correlation discounting, sequential stopping, distribution-free abstention, and absorbing Markov chain forecasting for `t3-swarm` (`crates/t3-swarm-core/src/reliability.rs`, SQLite schema `v3`).

---

## 1. Motivation & System Overview

Multi-agent LLM swarms routinely suffer from five systemic failure modes when aggregating judgments and governing execution loops:

1. **Conformity shift (peer anchoring):** When reviewers observe peer verdicts before submitting their own, later votes anchor toward early errors instead of contributing independent signal.
2. **Correlated judge collapse:** Naive majority voting assumes independent voters (Condorcet Jury Theorem). In practice, multiple instances of the same model family share training biases and correlated failure modes, inflating apparent consensus.
3. **Uncalibrated and asymmetric errors:** Treating a noisy, sycophantic, or adversarial verifier equally with a calibrated expert degrades posterior accuracy, and ignoring asymmetric false-positive vs. false-negative costs causes premature merges or wasted retries.
4. **Overconfident automation under shift:** Point probabilities without finite-sample coverage guarantees fail silently on out-of-distribution tasks.
5. **The martingale trap in retry loops:** Monitoring only single-step pass probability hides absorbing failure risk (e.g., exhausting retry budgets or entering closed error cycles).

The Mathematical Reliability Engine addresses all five failure modes in a deterministic, zero-BLAS pure-Rust pipeline:

```mermaid
flowchart LR
    V["Blind Votes\n(SHA-256 Commit-Reveal)"] --> DS["Beta-Binomial\nDawid-Skene Calibration"]
    DS --> CD["Correlation Discounting\n(Kish n_eff / VIF / GLS / 1/sqrt(m))"]
    CD --> SPRT["Cost-Aware Wald-SPRT\nStopping Governor"]
    SPRT --> CONF["Split-Conformal Abstention\n& Error Attribution"]
    SPRT --> DTMC["Absorbing DTMC Forecast\nN=(I-Q)^(-1), B=N*R"]
    CONF --> DB[("SQLite v3\nagent_calibration\nblind_votes\nreliability_evals")]
    DTMC --> DB
```

---

## 2. Mathematical Foundations & Literature Citations

### 2.1 Conformity-Shift Defense via Blind Commit-Reveal (`SHA-256`)

To eliminate anchoring and herding across peer reviewers within a round:

1. **Commit phase:** Each voter `i` picks a secret nonce and optional salt, forms the canonical delimiter-safe preimage:
   $$\text{preimage}_i = \text{vote\_bit}_i \;\|\; \text{`|`} \;\|\; \text{fmt}_6(\text{conf}_i) \;\|\; \text{`|`} \;\|\; \text{nonce}_i \;\|\; \text{`|`} \;\|\; \text{salt}_i$$
   where $\text{vote\_bit}_i \in \{0, 1\}$, $\text{conf}_i \in [0, 1]$ is normalized (`-0.0 -> 0.0`) and formatted to 6 decimal places, and `nonce`/`salt` forbid `|` and NUL (`\0`) to prevent delimiter-injection collisions. The voter stores `h_i = lowercase_hex(SHA-256(preimage_i))` in `blind_votes`.
2. **Reveal phase:** Only after all commitments in `(swarm_id, target_id, round)` are persisted do voters reveal `(vote, confidence, nonce, salt)`. Verification recomputes the digest and checks `voter_id`, normalized `model_family`, and digest equality via a constant-time byte comparison (`constant_time_eq`). Any mismatch rejects the vote with `ReliabilityError::CommitmentMismatch`.

---

### 2.2 Cost-Aware Bayesian / Dawid–Skene Judge Calibration (`arXiv:2601.01522`)

Each annotator `j` in domain `d` and model family `f` is modeled by a latent confusion matrix with sensitivity $s_j = P(v_j = 1 \mid y = 1)$ and specificity $t_j = P(v_j = 0 \mid y = 0)$ placed under independent conjugate Beta priors:

$$s_j \sim \operatorname{Beta}(\alpha^{\text{sens}}_j, \beta^{\text{sens}}_j), \qquad t_j \sim \operatorname{Beta}(\alpha^{\text{spec}}_j, \beta^{\text{spec}}_j)$$

**Posterior moments:**

$$\mathbb{E}[s_j] = \frac{\alpha^{\text{sens}}_j}{\alpha^{\text{sens}}_j + \beta^{\text{sens}}_j}, \qquad \operatorname{Var}(s_j) = \frac{\alpha^{\text{sens}}_j \beta^{\text{sens}}_j}{(\alpha^{\text{sens}}_j + \beta^{\text{sens}}_j)^2(\alpha^{\text{sens}}_j + \beta^{\text{sens}}_j + 1)}$$

and analogously for $t_j$.

**Conjugate labeled update:** On ground truth $y \in \{0,1\}$ and prediction $v \in \{0,1\}$, increment `alpha_sens` (TP), `beta_sens` (FN), `alpha_spec` (TN), or `beta_spec` (FP) by 1 and increment `sample_count`.

**Per-vote log-likelihood ratio (LLR):** Using clamped expectations $\tilde{s}_j, \tilde{t}_j \in [\varepsilon, 1 - \varepsilon]$:

$$\operatorname{LLR}_j(v_j) = \begin{cases} \ln\!\left(\dfrac{\tilde{s}_j}{1 - \tilde{t}_j}\right) & \text{if } v_j = 1 \\[8pt] \ln\!\left(\dfrac{1 - \tilde{s}_j}{\tilde{t}_j}\right) & \text{if } v_j = 0 \end{cases}$$

Key properties:
- A random judge ($\tilde{s}_j = \tilde{t}_j = 0.5$) contributes $\operatorname{LLR}_j = 0$.
- A rubber-stamp judge ($\tilde{s}_j = 0.99, \tilde{t}_j = 0.01$) contributes $\operatorname{LLR}_j(1) = 0$.
- An adversarial/inverted judge ($\tilde{s}_j = \tilde{t}_j = 0.1$) automatically has its vote sign flipped.

**Unlabeled MAP-EM refinement:** Given an `N x J` binary vote matrix with optional abstentions (`None`), `dawid_skene_em` initializes item posteriors $\gamma_i$ from clamped per-item majority votes ($[0.05, 0.95]$, ties/empty set to $0.5$) to break label-switching symmetry, then iterates:
- **M-step:** Update prevalence $\pi = \frac{1 + \sum_i \gamma_i}{2 + N}$ (uniform $\operatorname{Beta}(1,1)$ prior) and posterior Beta parameters using expected confusion counts $\sum_i \gamma_i \mathbb{I}(v_{ij}=1)$, etc.
- **E-step:** Recompute $\gamma_i = \exp(\log p_{i1} - \operatorname{LSE}(\log p_{i1}, \log p_{i0}))$ and exact observed-data log-likelihood until $\max_i |\gamma_i^{(t)} - \gamma_i^{(t-1)}| < \text{tol}$.

---

### 2.3 Condorcet Jury Theorem & Kish Effective Sample Size `n_eff` (`arXiv:2605.29800`)

The classical Condorcet Jury Theorem guarantees that majority accuracy approaches $1$ as the number of *independent* competent voters $k \to \infty$. As shown in `arXiv:2605.29800`, correlated LLM judges violate independence and rapidly saturate effective voting power. For instance, **9 equicorrelated judges with pairwise correlation $\rho = 0.391$ collapse to**:

$$n_{\text{eff}} = \frac{k}{1 + (k - 1)\rho} = \frac{9}{1 + 8 \cdot 0.391} = \frac{9}{4.128} \approx 2.18 \text{ effective votes}$$

The engine provides four complementary correlation-discounting primitives:

1. **Kish effective sample size (weight dispersion):**
   $$n_{\text{eff}}^{\text{Kish}} = \frac{\left(\sum_{i=1}^{k} w_i\right)^2}{\sum_{i=1}^{k} w_i^2}$$
2. **Equicorrelated judge collapse:**
   $$n_{\text{eff}}(\rho) = \frac{k}{1 + (k - 1)\rho}$$
3. **Variance-inflation correlation matrix adjustment:**
   $$n_{\text{eff}}^{\text{VIF}}(R) = \frac{k^2}{\mathbf{1}^\top R \mathbf{1}}$$
4. **Regularized GLS effective sample size:**
   $$n_{\text{eff}}^{\text{GLS}}(R, \lambda) = \mathbf{1}^\top (R + \lambda I)^{-1} \mathbf{1}$$
   solved directly via Gaussian elimination with partial pivoting (`solve_linear_system`).
5. **Same-family $1/\sqrt{m_f}$ discount:** When pairwise correlations are not empirically measured, voters are grouped by normalized `model_family` (trimmed, ASCII lowercase) of size $m_f$, assigning each voter weight $w_i = 1/\sqrt{m_f}$. Consequently, 9 judges from 1 model family contribute an effective multiplier of $9/\sqrt{9} = 3.0$, whereas 9 judges from 9 distinct model families retain $9.0$.

The discounted Bayesian posterior log-odds are:

$$\ell_{\text{post}} = \operatorname{logit}(\pi_0) + \sum_{i=1}^{k} w_i \operatorname{LLR}_i(v_i), \qquad P(y = 1 \mid \mathbf{v}) = \sigma(\ell_{\text{post}})$$

---

### 2.4 Cost-Aware Wald Sequential Probability Ratio Test (`arXiv:2605.19193`)

Instead of spending tokens on a fixed panel size, the Wald-SPRT governor stops as soon as discounted cumulative evidence crosses either decision boundary for target Type I error $\alpha \in (0,1)$, Type II error $\beta \in (0,1)$ ($\alpha + \beta < 1$), prior $\pi_0 \in (0,1)$, and asymmetric error costs $c_{\text{fp}}, c_{\text{fn}} > 0$:

$$A = \ln\!\left(\frac{1 - \beta}{\alpha}\right), \qquad B = \ln\!\left(\frac{\beta}{1 - \alpha}\right)$$

Incorporating asymmetric error costs and prior odds yields the threshold shift:

$$\Delta = \ln\!\left(\frac{c_{\text{fp}}}{c_{\text{fn}}}\right) - \operatorname{logit}(\pi_0), \qquad A_{\text{eff}} = A + \Delta, \qquad B_{\text{eff}} = B + \Delta$$

Decision rule on cumulative discounted log-likelihood ratio $\Lambda = \sum_i w_i \operatorname{LLR}_i(v_i)$:

- `Accept` if $\Lambda \ge A_{\text{eff}}$
- `Reject` if $\Lambda \le B_{\text{eff}}$
- `Continue` otherwise (request additional independent verification)

Increasing the false-positive cost ratio $c_{\text{fp}} / c_{\text{fn}}$ (e.g., `10:1` for production security gates) raises both thresholds by $\ln(10) \approx 2.3026$, forcing stronger evidence before accepting.

---

### 2.5 Split-Conformal Abstention (`arXiv:2405.01563`) & Error Attribution (`arXiv:2605.06788`)

Given $n$ exchangeable calibration nonconformity scores $s_1, \dots, s_n$ (e.g., $s_i = 1 - \hat{p}_{y_i}$) and miscoverage target $\alpha \in (0, 1)$, define the finite-sample rank:

$$k = \left\lceil (n + 1)(1 - \alpha) \right\rceil, \qquad \hat{q}_{1-\alpha} = \begin{cases} s_{(k)} & \text{if } 1 \le k \le n \\ +\infty & \text{if } k > n \text{ (or } n = 0\text{)} \end{cases}$$

For a new candidate with calibrated class probabilities $\mathbf{p}$ and nonconformity scores $s_c = 1 - p_c$, the prediction set is:

$$\mathcal{C}(\mathbf{p}) = \{ c : 1 - p_c \le \hat{q}_{1-\alpha} \}$$

- **Abstention trigger:** `should_abstain == true` iff $|\mathcal{C}(\mathbf{p})| \ne 1$.
  - $|\mathcal{C}| = 0$ signals distribution shift / overconfident mismatch.
  - $|\mathcal{C}| \ge 2$ signals ambiguity or insufficient calibration samples ($\hat{q} = +\infty$).
  - $|\mathcal{C}| = 1$ emits the unique covered class.

**Conformal agent error attribution (`arXiv:2605.06788`):** For a failed run involving $m$ agents, each agent $i$ carries an observed nonconformity score $r_i$ and its calibration history $\text{cal}_i$ of size $n_i$:

$$p_i = \frac{1 + \#\{s \in \text{cal}_i : s \ge r_i\}}{n_i + 1}, \qquad u_i = -\ln(p_i), \qquad \text{share}_i = \frac{u_i}{\sum_{j=1}^m u_j}$$

(falling back to uniform $1/m$ when $\sum_j u_j = 0$). Agents with $r_i > \hat{q}_{1-\alpha, i}$ are flagged with `exceeded_quantile = true`.

---

### 2.6 Martingale Trap vs. Absorbing DTMC Forecasting

Treating iterative task states (`Coding`, `Verifying`, `Reviewing`, ...) as a memoryless martingale hides structural failure risk. Modeling a workflow with $t$ transient states and $a$ absorbing states (`Verified`, `FailedBudget`, etc.) in canonical transition form yields:

$$P = \begin{pmatrix} Q & R \\ 0 & I_a \end{pmatrix}$$

where $Q \in \mathbb{R}_{\ge 0}^{t \times t}$, $R \in \mathbb{R}_{\ge 0}^{t \times a}$, and every row of $[Q \;\; R]$ sums to $1$. When $\rho(Q) < 1$, $(I_t - Q)$ is invertible and yields:

- **Fundamental matrix:** $N = (I_t - Q)^{-1}$, where $N_{ij}$ is the expected number of visits to transient state $j$ starting from $i$.
- **Expected steps to absorption:** $\mathbf{t} = N \mathbf{1}_t$.
- **Absorption probabilities:** $B = N R \in [0,1]^{t \times a}$, where $B_{ik}$ is the exact probability of terminating in absorbing state $k$ from transient state $i$.

**Worked analytical example (2-state retry loop):** With transient states `{Coding (0), Verifying (1)}` and absorbing states `{Verified (0), FailedBudget (1)}`:

$$Q = \begin{pmatrix} 0 & 0.8 \\ 0.3 & 0 \end{pmatrix}, \qquad R = \begin{pmatrix} 0 & 0.2 \\ 0.6 & 0.1 \end{pmatrix}$$

gives $\det(I - Q) = 1 - 0.24 = 0.76$, $N = \frac{1}{0.76}\begin{pmatrix} 1.0 & 0.8 \\ 0.3 & 1.0 \end{pmatrix}$, expected steps from `Coding` $t_0 = 1.8 / 0.76 \approx 2.368$, and absorption probabilities $B_{0,0} = P(\text{Verified} \mid \text{Coding}) = 0.48 / 0.76 \approx 0.6316$ and $B_{0,1} = 0.28 / 0.76 \approx 0.3684$.

If a workflow contains a closed transient cycle or self-loop with probability $1$, $(I - Q)$ is singular and `solve_absorbing_dtmc` returns `ReliabilityError::SingularMatrix`.

---

## 3. SQLite Schema v3 (`0003_reliability.sql`)

Migration `0003_reliability.sql` is **purely additive** (`CREATE TABLE IF NOT EXISTS` + indexes only; never toggles `PRAGMA foreign_keys` or rebuilds existing v1/v2 tables). `crates/t3-swarm-core/src/db/migrations.rs` registers version `3` and sets `MAX_SUPPORTED_VERSION = 3`.

### 3.1 `agent_calibration`
Stores cross-swarm Beta-Binomial calibration posteriors per `(agent_key, domain, model_family)`.
- `PRIMARY KEY (agent_key, domain, model_family)`
- `alpha_sens`, `beta_sens`, `alpha_spec`, `beta_spec` (`REAL NOT NULL`, defaults `2.0, 1.0, 2.0, 1.0`, each `CHECK (> 0.0)`)
- `sample_count` (`INTEGER NOT NULL DEFAULT 0`, `CHECK (>= 0)`)
- `updated_at` (`TEXT NOT NULL`)
- Index: `idx_agent_calibration_domain_family (domain, model_family)`

### 3.2 `blind_votes`
Persists SHA-256 commit-reveal ballots per swarm target and round.
- `vote_id` (`TEXT PRIMARY KEY`), `swarm_id` (`FK -> swarms ON DELETE CASCADE`), `target_id`, `round` (`CHECK (>= 1)`), `voter_id`, `model_family`
- `UNIQUE (swarm_id, target_id, round, voter_id)`
- `commitment_hash`: `CHECK (length(commitment_hash) = 64 AND commitment_hash NOT GLOB '*[^0-9a-f]*')`
- Atomic reveal invariant: either all four `revealed_vote`, `revealed_confidence`, `revealed_nonce`, `revealed_at` are `NULL`, or all four are `NOT NULL` with `revealed_vote IN (0, 1)`, `revealed_confidence BETWEEN 0.0 AND 1.0`, and non-empty `revealed_nonce`.
- Indexes: `idx_blind_votes_swarm_target_round`, `idx_blind_votes_swarm_voter`

### 3.3 `reliability_evals`
Stores immutable evaluation snapshots emitted by individual modules or composite verification gates.
- `eval_id` (`TEXT PRIMARY KEY`), `swarm_id` (`FK -> swarms ON DELETE CASCADE`), `target_id`
- `method`: `CHECK (method IN ('dawid_skene', 'sprt', 'conformal', 'absorbing_dtmc', 'composite'))`
- `posterior_prob` (`[0.0, 1.0]` or `NULL`), `n_eff` (`>= 0.0` or `NULL`), `sprt_llr` (`REAL` or `NULL`), `sprt_decision` (`'accept' | 'reject' | 'continue'` or `NULL`), `conformal_abstain` (`0 | 1`), `absorption_prob` (`[0.0, 1.0]` or `NULL`), `metadata_json` (`CHECK (json_valid(metadata_json))`), `created_at`
- Indexes: `idx_reliability_evals_swarm_target_created`, `idx_reliability_evals_swarm_method`

---

## 4. Public Rust API Surface (`crates/t3-swarm-core/src/reliability.rs`)

Exported via `pub mod reliability;` in `crates/t3-swarm-core/src/lib.rs`:

- **Constants:** `PROB_EPS` (`1e-9`), `SINGULAR_PIVOT_EPS` (`1e-12`), `DEFAULT_RIDGE_LAMBDA` (`1e-6`), `MARKOV_ROW_SUM_TOL` (`1e-9`).
- **Error & Shared Types:** `ReliabilityError` (converts into `CoreError::InvalidArgument`), `ReliabilityMethod`, `ReliabilityEvalSnapshot`.
- **Math Helpers:** `clamp_prob`, `logit`, `sigmoid`, `log_sum_exp`.
- **Blind Commit-Reveal:** `BlindVoteCommitment`, `BlindVoteReveal`, `compute_commitment_hash`, `verify_commitment`, `commit_vote`, `verify_blind_reveal`.
- **Dawid–Skene:** `BetaBinomialCalibration` (`new`, `weakly_informative`, `uniform`, `expected_sensitivity`, `expected_specificity`, `sensitivity_variance`, `specificity_variance`, `update`, `update_counts`, `vote_llr`), `CalibratedVote`, `BayesianAggregation`, `dawid_skene_posterior`, `dawid_skene_family_discounted_posterior`, `DawidSkeneEmResult`, `dawid_skene_em`.
- **Correlation Discounting:** `kish_effective_sample_size`, `equicorrelated_n_eff`, `correlation_effective_sample_size_vif`, `correlation_effective_sample_size_gls`, `family_discount_weights`, `family_effective_multiplier`.
- **Wald-SPRT:** `SprtDecision`, `SprtConfig`, `SprtEvaluation`, `evaluate_sprt_llr`, `evaluate_sprt_votes`.
- **Split-Conformal:** `conformal_quantile`, `ConformalPredictionSet`, `conformal_prediction_set`, `ConformalBinaryDecision`, `conformal_binary_decision`, `should_abstain`, `AgentConformalTrace`, `AgentErrorAttribution`, `conformal_error_attribution`.
- **Linear Algebra & DTMC:** `solve_linear_system`, `invert_matrix`, `AbsorbingDtmcSolution` (`absorption_prob`, `expected_steps_from`), `solve_absorbing_dtmc`.

---

## 5. Numerical Stability & Security Guards

| Guard | Value / Rule | Purpose |
|---|---|---|
| Probability clamping | `PROB_EPS = 1e-9` | Prevents `ln(0)` and division by zero in `logit` and `vote_llr`. |
| Stable sigmoid & LSE | Branch on `x >= 0` / shift by `max(a, b)` | Avoids `exp()` overflow for extreme cumulative LLRs. |
| Partial pivoting | Max `|a[r][col]|` swap; `SINGULAR_PIVOT_EPS = 1e-12` | Minimizes round-off growth; rejects singular/closed-cycle matrices cleanly. |
| Ridge regularization | `DEFAULT_RIDGE_LAMBDA = 1e-6` | Stabilizes GLS inversion `(R + lambda * I)^(-1)` for collinear judges. |
| DTMC stochasticity & sign | `MARKOV_ROW_SUM_TOL = 1e-9` | Rejects malformed rows and negative `N` entries; clamps `-1e-9..0` dust to `0.0`. |
| Conformal rank tolerance | `RANK_ROUND_TOL = 1e-12` | Prevents IEEE-754 overshoot (e.g., `17.000000000000004` rounding up to `18`). |
| Conformal edge overflow | `k > n` or `n == 0` -> `f64::INFINITY` | Preserves valid finite-sample coverage guarantee under small sample sizes. |
| Delimiter-safe hashing | Forbid `|` and `\0`; `:.6` conf; `-0.0 -> 0.0` | Prevents canonicalization collisions in SHA-256 commitments. |
| Constant-time compare | `constant_time_eq` (XOR-accumulate) | Eliminates early-exit timing leaks when checking commitment hashes. |

---

## 6. Calibration & Runtime Workflow

This section describes how to integrate the reliability primitives. Factory gate updates do not run this sequence. The daemon enforces human approval on marked gates while the Coordinator reviews pack verification and evidence requirements.

1. **Prior seeding:** Load `(alpha_sens, beta_sens, alpha_spec, beta_spec)` from `agent_calibration`; default unseen agents to `BetaBinomialCalibration::weakly_informative()`.
2. **Blind commit round:** Collect `BlindVoteCommitment` rows into `blind_votes` before sharing any peer verdict.
3. **Verified reveal round:** Verify each `BlindVoteReveal` with `verify_blind_reveal`; update `blind_votes` atomically only upon pass.
4. **Sequential aggregation:** Run `evaluate_sprt_votes` with `apply_family_discount = true` (or empirical `R` via `correlation_effective_sample_size_gls` when enough paired history exists) and domain-appropriate `cost_fp`/`cost_fn`.
5. **Conformal safety check:** Run `conformal_binary_decision` against historical nonconformity scores for the domain. If `should_abstain == true`, escalate to a human approval gate instead of auto-merging.
6. **Workflow forecasting:** Update empirical transition counts `(Q, R)` across task stages and call `solve_absorbing_dtmc` to surface `P(Verified)` and expected retry steps before budget exhaustion.
7. **Post-outcome calibration & attribution:** Persist the snapshot into `reliability_evals`. Once ground-truth outcome arrives (tests/CI/human verdict), update `agent_calibration` via `update()` and, on failures, run `conformal_error_attribution` to localize the anomalous agent.
