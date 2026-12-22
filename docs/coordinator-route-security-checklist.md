# Security Review Checklist for New Coordinator Routes

Recent reviews found missing admin authentication on flags, plugins and
tournament routes. Any pull request that adds or modifies an HTTP route under
`services/coordinator/` must complete this checklist before review. Reviewers
use the same list to gate the PR.

## Route security checklist

Run through every item for each new route (method + path). If an item does
not apply (e.g. a read-only public endpoint), say so explicitly in the PR
description rather than leaving it unchecked silently.

- **Authentication & authorization**
  - [ ] The route declares an auth level (public, authenticated player, or
    admin) and enforces it before any handler work runs.
  - [ ] Admin-only routes (feature flags, plugins, tournaments, config) check
    the admin middleware/guard — not merely a hidden or undocumented path.
  - [ ] Session or API-key validation failures return `401`/`403` and do not
    fall through to the handler.
- **Input validation & limits**
  - [ ] All path params, query params, and body fields are validated and
    bounded (types, ranges, max lengths); untrusted strings are never passed
    to storage, SQL, or shell unsanitized.
  - [ ] Collection/array inputs have an explicit maximum size and reject
    oversized payloads with a clear error before doing work.
- **Rate limiting**
  - [ ] The route is covered by the applicable rate-limit layer (or the PR
    documents why it is exempt, e.g. internal-only).
- **Audit logging**
  - [ ] State-changing requests emit an audit log entry with actor id,
    route, and outcome; logs carry no secrets or private hand data (see
    [log-redaction-policy.md](log-redaction-policy.md)).
- **CORS**
  - [ ] The route does not widen CORS beyond the shared coordinator policy;
    new origins require explicit maintainer approval in the PR.
- **Testing**
  - [ ] Route tests cover the happy path, auth rejection, invalid input,
    and any batch/size limit boundary. Tests run without a live MPC node
    (stub or mock the node client).

## Pointers

- Error responses follow the coordinator's shared error envelope — see
  [coordinator_api.md](coordinator_api.md) and [`docs/openapi.yaml`](openapi.yaml);
  update the spec in the same PR when the route surface changes.
- Side-channel requirements for MPC/crypto paths are covered by the PR
  template's security review section; this checklist complements it for
  HTTP route surface.
