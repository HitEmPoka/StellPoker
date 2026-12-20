# Bundle-size budget

CI checks the first-load JavaScript of every app route against a budget
(`.github/workflows/bundle-size.yml`, Issue #936). First-load JS is what the
browser has to download before a route can run: the runtime and framework
chunks shared by every page, plus the chunks of the route's layouts and page.
It is measured gzipped, matching the "First Load JS" column of `next build`.

## What CI does

On every pull request that touches `app/`:

1. Builds the app with `next build --experimental-build-mode=compile`. This
   step bundles and minifies exactly like a full build but skips type checking
   and prerendering, so the check doesn't depend on runtime env vars.
2. Runs `node scripts/bundle-budget.mjs`. It reads `.next/app-build-manifest.json`
   and `.next/build-manifest.json`, then gzips each route's files.
3. Compares the result with the latest report from `main` and writes a table of
   per-route sizes and deltas to the job summary and a sticky PR comment.
4. **Fails** if any route is over its budget, or if a route named in
   `app/bundle-budget.json` no longer exists.
5. **Warns** (without failing) if a route grew more than `maxGrowthPercent`
   compared with `main`.

On every push to `main`, the report and a rolling history of the last 200
commits (`bundle-size-history.json`) are uploaded as the `bundle-size-report`
artifact. Pull requests use it as their baseline, so the history shows how
sizes have moved over time.

## Running it locally

```bash
cd app
npx next build --experimental-build-mode=compile
node scripts/bundle-budget.mjs                  # prints the table, exits 1 on a breach
node scripts/bundle-budget.mjs --baseline old.json --out new.json --markdown report.md
```

## Budgets

The budgets live in `app/bundle-budget.json`, and each one records its rationale.

| Route | Budget | Size when set | Why |
| --- | ---: | ---: | --- |
| `/table/[id]` | 215 kB | 196.8 kB | Latency-critical game table; panels and the Stellar SDK load lazily (#937) |
| `/dashboard`, `/portfolio`, `/admin` | 400 kB | 378–390 kB | These still import the Stellar SDK eagerly. Temporary ceilings: lower them as those routes are split |
| every other route | 165 kB | 122–155 kB | Content routes; new heavy features should be lazy-loaded |

## When a check fails

- First check what grew. The PR comment shows the per-route delta. Run
  `ANALYZE`-style tooling or inspect `.next/static/chunks` locally to find the
  new dependency.
- Prefer a lazy load first: use `next/dynamic` for UI that isn't on screen at
  first paint, and `await import()` for SDK calls made in handlers and effects.
  `app/src/components/table-lazy-panels.tsx` shows the pattern.
- Raise a budget only with a reason. Edit the number and its `rationale` in the
  same PR so reviewers can see the trade-off.
- When a route gets smaller, lower its budget so the improvement can't quietly
  slip back.
