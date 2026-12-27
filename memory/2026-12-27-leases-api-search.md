# 2026-12-27 — Job leases, API consistency and search repair

## Changes

- Issue #88 and PR #89 cover worker lease handling, API contracts and search.
- Check the lease before locking a running job and again during its update.
  Poll the handler while renewal waits. Stop polling at the last confirmed
  lease or execution deadline. Wait for rollback before returning a lost lease.
- Migration 33 replaces the pending-only queue index with
  `jobs_queue_unfinished`. Read pending jobs and expired leases in one order.
  The existing job constraint ties completion to a non-null `finished_at`.
- Keep external posts and their attachments in one read-only snapshot after
  quota admission. Sort attachment IDs and validate organization names.
- Document query parameters and response schemas. Apply CORS to early API
  failures for allowed origins. Expose the retry delay to browser clients.
- Renew short idle sessions on each authentication. Only the API discovers
  configured OIDC providers at startup.
- Skip active indexing work before limiting repair batches. Preserve every
  new domain change. Disable membership jobs when profile search is off.
- Share read locks across members. Rebuild result order from authorized rows.
- Pass database and policy dependencies to each service. Keep account checks
  and audit writes in identity. Lock Cargo resolution for workspace tasks.
- Reuse the disposable storage bucket across test fixtures. Each object key
  includes the organization and file UUIDs.

## Decisions and constraints

- PostgreSQL owns lease authority and authentication. Local timers bound
  work during lock waits. External effects still require idempotency.
- Apply the index migration before startup. The standard deployment drains
  for pending migrations. Index creation can block writes to the jobs table.
  The reverse migration restores the previous index.
- Rust callers must update service constructors. Queue claims now expose
  the initial monotonic lease deadline. HTTP routes and queue payloads stay
  the same. Attachment order now follows ascending UUIDs.
- Idle windows below two minutes trade extra writes for timely renewal.
  Longer windows keep the one-minute interval. Absolute expiry is unchanged.
- Read paths lock the account before the organization. A membership change
  waits for readers. Mutations request their write lock from the start.
- Repair uses one transaction-level advisory lock per job kind. The scan
  ignores pending and running jobs with the same payload ID. Search repair
  keeps the existing payloads and regular write path.

## Validation

- Local `just check`, `just test-deployment`, and `just template-check` passed.
  The renamed copy also passed its identity tests. Seven Python tests passed.
- Local PostgreSQL and API suites passed. `just test-db` covered 42 cases,
  `just test-api` covered 34 and `just test-process` covered four.
- Three upload tests first failed on a reused SeaweedFS instance. Each new
  bucket reserved more volumes. All 20 volumes were allocated. After bucket
  reuse, `just test-files` passed nine cases and `just test-content` passed
  19 on that instance. The 19 cases also passed with fresh services.
- `just test-job-load` verified all 6,000 jobs, attempts and database effects
  across one, two and four worker pools in the smoke profile.
- The native k6 container initially could not read a private checkout. The
  Linux fixture now uses the non-root script owner's UID and GID. The scripts
  remain read-only. `just load-test-local` then passed with two API processes,
  266 requests, four workflows, two revocations and no failed checks.
- The first extended run exceeded 180 seconds in the one-pool case.
  In a temporary PostgreSQL table, the original plan sorted 16,000 pending
  rows to claim one. The unfinished index allowed an ordered scan with
  100,000 retained rows. The migration round trip kept the job rows intact.
  A locked first job did not hide the next ready job.
- With the new index, the first pool passed in 179.44 and 174.47 seconds.
  When statistics sampled a small pending queue, the state predicates still
  led to a bitmap scan and sort. The same statistics gave an ordered scan
  with `COALESCE(lease_until, available_at)`. Only running rows have a lease.
  A separate test confirms that provider delays do not block lease recovery.
- With the final query, `JOB_LOAD_PROFILE=extended just test-job-load` passed
  in the local debug build. With 100,000 retained rows per database, one,
  two and four pools completed 20,000 jobs each in 141.66, 91.16 and 62.01
  seconds. All 60,000 attempts succeeded. Each produced one database effect.
  This test excludes provider latency and keeps the 180-second limit per pool
  configuration.
- Regenerated OpenAPI with `just openapi`. The specification validator 0.9.0
  passed. All 76 HTTP operations kept their paths, methods and operation IDs.
- A blocked renewal initially let the handler run beyond its lease. The new
  regression failed before the timer change. An expiry recovery test also
  failed once during development. After the lock changes, all 21 PostgreSQL
  job tests passed. The three timing regressions passed five more runs each.
- A stalled indexer with 101 posts produced 100, then 1, then 0 repair jobs.
  A new edit still registered work during a running job.

## Remaining work

- See PR #89 for the hosted container, native ARM64 and two-node Kubernetes
  results. The local tests use disposable services and simulated providers.
  This change does not publish an image or deploy a service.
- A local Cargo audit reported an existing advisory for transitive
  `rsa 0.9.10`. The latest `openidconnect 4.1.0` requires `rsa ^0.9.2`.
  Update when a compatible provider dependency supports the fixed version.
