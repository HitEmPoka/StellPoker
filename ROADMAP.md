# StellPoker Public Roadmap

This roadmap outlines StellPoker's planned engineering priorities over the next two quarters (**Q1 2027** and **Q2 2027**), how issues are prioritized versus the backlog, and what is explicitly out of scope.

For current testnet deployment status and technical architecture, see [README.md](README.md) and [PROJECT.md](PROJECT.md).

---

## Planning Horizon (Q1 2027 – Q2 2027)

| Quarter | Milestone | Theme | Target Scope |
|---|---|---|---|
| **Q1 2027** | M1: Security, Governance & Operator Hardening | Production Safety | Runtime auth/auditability, edge gateway rate limiting, sequence/settlement durability |
| **Q1 2027** | M2: CI Reliability & Contributor Clarity | Engineering Velocity | Quarantine dedupe, public triage ordering, MPC benchmark budgets |
| **Q2 2027** | M3: Accessibility & Table Polish | Player Experience | Reduced-motion compliance, mobile viewport polish, RTL/i18n completeness |
| **Q2 2027** | M4: Independent MPC Committee & Mainnet Readiness | Production Launch Prep | Multi-operator key ceremony, staging soak tests, mainnet pre-flight readiness |

---

## Milestones & Priority Issues

### M1: Security, Governance & Operator Hardening (Q1 2027)

**Theme:** Close unauthenticated mutation surfaces, harden on-chain submission reliability, and protect coordinator endpoints at the edge.

**Priority Issues:**
- **#961** — Record an audit trail and require authenticated admin RBAC for every runtime feature-flag mutation.
- **#349** — Rate-limited public API gateway (AWS WAFv2 rate-based rules, managed rule groups, request logging) in front of the coordinator (`TODO.md`).
- **#884** — Wire `mpc_node::crypto::feldman::verify_before_deal` into MPC node startup so key-ceremony commitments are enforced on every deal session.
- **#954 / #956** — Harden Soroban sequence reservation and durable settlement event confirmation under concurrent table traffic.

**Blocked / Dependencies:**
- Edge WAF deployment (#349) depends on staging Terraform drift verification before production rollout.

**Exit Criterion:**
All coordinator admin mutations enforce authenticated RBAC and emit queryable audit records; edge rate limiting and sequence-safe Soroban submission pass staging load and chaos checks with zero unauthenticated mutation paths.

---

### M2: CI Reliability & Contributor Clarity (Q1 2027)

**Theme:** Keep CI signals trustworthy, prevent tracker noise, and enforce measurable resource budgets.

**Priority Issues:**
- **#996** — Consolidate duplicate flaky-test quarantine issues, enforce automated dedupe checks, and route status reporting to `benchmark_data/flaky_dashboard.md`.
- **#998** — Publish and maintain this public roadmap and milestone plan, triaging open issues into scheduled milestones or `backlog`.
- **#886** — Measure and enforce `MPC_BENCH_MAX_RSS_MIB` peak-memory budgets across 2–6 player deals in `circuits/BENCHMARKS.md`.

**Exit Criterion:**
At most one open canonical issue exists per quarantined test in the tracker; CI refuses to open duplicates; contributor onboarding and issue templates link directly to current milestone priorities; circuit and MPC RSS regression checks pass on `main`.

---

### M3: Accessibility & Table Polish (Q2 2027)

**Theme:** Ensure gameplay is legible, responsive, and comfortable for every player on desktop and mobile devices.

**Priority Issues:**
- **#931** — Honour `prefers-reduced-motion` and an immediate in-app reduced-motion override across card flips, chip animations, and world effects while keeping dealing order legible via static cues.
- **#621 / #60** — Complete RTL layout verification and English/Spanish i18n coverage across table modals and tooltips.
- **#175 / #176** — Finalize mobile bottom action bar and live hand-timeline scrubbing usability on narrow viewports (`>= 375px`).

**Exit Criterion:**
Zero non-essential animations run when reduced motion is enabled; core table flows (`join`, `deal`, `bet`, `reveal`, `showdown`) pass accessibility and mobile layout checks without frame drops or overlapping controls.

---

### M4: Independent MPC Committee & Mainnet Readiness (Q2 2027)

**Theme:** Graduate from demo MPC infrastructure to independently operated committee nodes ready for Stellar mainnet settlement.

**Priority Issues & Workstreams:**
- Out-of-band multi-operator key ceremony using `mpc-enroll verify` and on-chain commitment verification (`docs/mpc-key-enrollment.md`, `docs/mpc-operator-onboarding.md`).
- Node build-provenance attestation and secure decommission/reshuffle drills (`docs/node-attestation.md`, `docs/node-decommission-reshuffle.md`).
- Full mainnet pre-flight checklist execution and Soroban RPC infrastructure sizing (`MAINNET_MIGRATION.md`, `docs/soroban-rpc-node.md`).

**Blocked / Dependencies:**
- Depends on M1 (security hardening) and M2 (CI stability) completion, plus coordinated availability of 3 independent node operators.

**Exit Criterion:**
Three independent node operators complete key enrollment and attestation, sustain multi-table deal/reveal/showdown soak tests in staging without coordinator or contract errors, and sign off on every item in the `README.md` and `MAINNET_MIGRATION.md` mainnet pre-flight checklists.

---

## Triage & Backlog Policy

Issues in the repository are organized into three buckets:

1. **Milestone-assigned (`Q1 2027` / `Q2 2027`)** — Committed work tied to one of the milestones above, prioritized ahead of general enhancements.
2. **`backlog`** — Valid bugs, feature requests, and optimizations that are not scheduled in the current two-quarter window. Contributors are welcome to pick up `backlog` items once they align with an open issue, especially items labeled `good first issue`.
3. **`blocked`** — Issues waiting on an external dependency, upstream toolchain release, or prerequisite milestone (linked in the issue comments).

---

## What We Are Not Doing

To keep scope focused and protect core cryptographic guarantees, the following are explicitly **out of scope**:

- **Trusted-dealer or custodial server shortcuts** — The coordinator will never hold plaintext decks or player private keys; card privacy stays enforced by 3-party REP3 MPC.
- **Additional poker variants in core contracts** — Omaha, Stud, and non-Hold'em variants are out of scope until Texas Hold'em is hardened and live on mainnet.
- **Fiat on-ramps, KYC, or off-chain custodial chip ledgers** — All buy-ins, pots, and payouts settle non-custodially via Soroban smart contracts.
- **Alternative proving systems** — Core circuits remain Noir + Barretenberg UltraHonk targeting Stellar Protocol 25/26 BN254 host functions.
- **Unbounded issue generation for test telemetry** — Flaky test metrics and historical runs are consolidated in `benchmark_data/flaky_dashboard.md` rather than opening repeated tracker issues.
