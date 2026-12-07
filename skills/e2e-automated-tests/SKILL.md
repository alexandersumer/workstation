---
name: e2e-automated-tests
description: "Create or harden real automated end-to-end tests. Use when the user wants durable E2E regression coverage, smoke or acceptance tests, CI/test-lane proof, or an automated test that boots the real system and hits public boundaries. The skill writes the test, wires it into the right lane, and proves it catches real regressions unless blocked by unavailable infrastructure."
---

Create or strengthen an automated E2E for `$ARGUMENTS`, recent changes, or the conversation target. Deliver the test, its lane wiring, and verification. For one-off runtime QA without automated tests, use `e2e-live-check`.

## Discover the real path

Read the effective diff, applicable repo instructions, and the code that establishes the public boundary, startup, dependencies, auth/context, readiness, cleanup, and existing E2E lane. Inspect command implementations where names or docs are ambiguous; a script named “smoke” is not proof of its behavior.

Prefer an existing lane and repo-owned clients that handle auth, routing, headers, and tenant context. Preserve required values, defaults, and intentional omissions, including negative cases. Do not invent deployed headers or tenant identifiers. Use external simulators only for uncontrollable third parties outside the behavior under test, speaking their real protocol.

Use bounded help/version/status calls for discovery. Before starting the runtime, state in a few lines the boundary, the real backends, the main and negative cases, and the lane. When the request authorizes execution, proceed without an approval checkpoint.

## Implement and run

1. Add the smallest idiomatic test that drives the real public API, UI, CLI, worker trigger, or protocol from outside the engine and observes the product outcome (responses, persisted state, events, files, or other effects).
2. Cover the main scenario and the highest-risk edge or negative case from the changed behavior through the same real boundary. Explain meaningful omissions; do not pursue exhaustive coverage.
3. Wire the test into the existing discoverable local E2E command and CI/test lane, or the smallest adjacent lane if none owns the boundary. Required CI mode must fail when required infrastructure is absent; optional local availability gating must not masquerade as a pass.
4. Start or reach the real engine and required backends. Prove readiness with a probe that covers the selected boundary; process startup or an unrelated healthcheck is insufficient. Track created processes/resources and collect failure artifacts. Use existing authorization and request only missing permissions for the chosen action.
5. Run the exact E2E command and fix in-scope test, wiring, or product defects. Add a guard against fake paths or lost lane wiring only when an existing gap justifies it.
6. Prove the main scenario catches a realistic regression: temporarily break the relevant code, config, or fixture in the local checkout and runtime, observe the expected failure, restore, and rerun green. One break is enough; an earlier fail-then-pass on the same test and code counts. Never break a shared deployment. If the break is unsafe, say so.
7. Clean up created resources and processes, preserve useful artifacts, inspect the final diff, and report any intentionally retained runtime or resource.

Do not substitute mocks or fake backends inside the tested path, internal helpers, test-only endpoints, bypass flags, broad sleeps, skipped failures, weak snapshots, or “server starts” assertions for E2E evidence.

## Resolve obstacles

Repair in-scope setup problems from logs, readiness, config, and lane wiring. Use `auth-preflight` for missing or expired access and command approval for sandbox restrictions, then resume. A timeout or unavailable client does not prove the capability is unavailable; try one supported equivalent route without changing identity or weakening the contract. Request a necessary human action as soon as you find it and continue independent work. When an obstacle survives two attempts that produce new evidence, mark that path blocked and finish the rest.

## Finish

Done means a wired test that passes the main and edge cases against the real boundary and backends, regression proof or its safety limit, and cleanup.

Report the tested behavior and route, the command and result, omitted cases, regression proof, changed files, and any blocker, proportional to the work. Do not end with only a plan or claim behavior you did not observe.
