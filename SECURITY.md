# Security Policy

## Reporting a Vulnerability

**Do not open public GitHub issues for security vulnerabilities.** Report findings privately via:
- **GitHub Private Vulnerability Reporting:** [New Security Advisory](https://github.com/HitEmPoka/StellPoker/security/advisories/new)
- **Email:** `security@stellpoker.io`

Include a description of the issue, reproduction steps or proof of concept, affected component(s), and potential impact.

## Scope

### In Scope
- Soroban smart contracts (`contracts/`)
- Zero-knowledge circuits (`circuits/`)
- MPC nodes and coordinator services (`services/node/`, `services/coordinator/`)
- Next.js web application (`app/`)

### Out of Scope
- Third-party dependencies, Stellar/Soroban RPC providers, and external wallets
- Denial-of-service (DoS/DDoS), rate-limit exhaustion, or social engineering
- Findings already publicly disclosed or lacking demonstrable security impact

## Response SLAs & Triage Path

1. **Acknowledgement:** Within **48 hours** of receipt.
2. **Initial Triage & Severity Assessment:** Within **5 business days**, including confirmation of reproducibility and CVSS-based severity classification.
3. **Remediation Targets:**
   - **Critical:** Fix or mitigation within **7 days**.
   - **High:** Fix or mitigation within **14 days**.
   - **Medium / Low:** Scheduled in the next regular release cycle (within **30–90 days**).
4. **Coordinated Disclosure:** We coordinate public disclosure and advisory publication with the reporter once a fix is deployed.

## Safe Harbour

We will not pursue legal action against researchers who conduct good-faith security testing that:
- Avoids accessing, modifying, or exfiltrating user funds or private data.
- Avoids service disruption, spam, or automated high-volume scanning against production endpoints.
- Reports findings promptly and keeps details confidential until a fix is released.

## Hall of Fame

We thank the following security researchers for responsibly disclosing vulnerabilities to StellPoker:

| Researcher | Report | Date |
| --- | --- | --- |
| _No reports yet_ | — | — |
