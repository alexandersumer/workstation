---
name: execute-plan
description: Implement an existing plan or spec through reachable behavior and verification. Use when the user asks to execute, carry out, or finish a planning artifact.
---

Implement `$ARGUMENTS` or the most relevant planning artifact you can find.

Implement every requirement in the requested scope in this turn: the whole artifact unless the user named a phase, chunk, or PR. Scaffolding, types, TODOs, docs, or a finished first phase is not done. Deliver behavior reachable through the repository's real entry points.

## Before editing

Read the scope's requirements, dependencies, and acceptance checks, the applicable repository instructions, and the modules and tests you will touch. When a path or check in the plan is stale and the intent is clear, adapt it and note the adaptation in one line. Ask only about contradictions that change scope, behavior, or safety, and keep building the unaffected parts while you wait.

For multi-step work, track the remaining requirements in the existing plan or task list rather than a new one.

## Build

Build production code, wiring, tests, and required docs or config together. Add a test only when it catches a realistic regression that no stronger existing test covers. If no existing check can prove a requirement, add the smallest targeted check. When acceptance needs the running system, use `e2e-automated-tests` or `e2e-live-check` instead of listing it as remaining.

Change test infrastructure, build config, or dependencies only when a planned requirement needs it, with the smallest compatible change. No suppressions, baselines, skipped tests, or placeholder TODOs.

## Verify and finish

Run targeted checks as each requirement lands, then the broader suite once if the change crosses shared code. Re-read the artifact and account for every in-scope requirement. Keep working while any requirement is unimplemented or unverified and you can act on it.

Defer a requirement only when the user descoped it or a concrete blocker prevents it. Confirm the blocker is real with one attempt at a safe alternative, then continue the independent requirements.

Final, under 20 lines:
```text
Artifact: <path or inline>
Implemented:
- <behavior>: <files> — `<command>` -> <result>
Deferred: <item and its user decision or blocker, or None>
```
