---
name: create-plan
description: Write a saved spec, proposal, design document, or implementation plan. Use when the user requests a planning artifact or output file; use create-chat-plan for planning directly in conversation.
---

Use `$ARGUMENTS` or the conversation context as the seed. Write the requested spec, design, proposal, or implementation plan. Keep implementation steps in the same file when that is sufficient; add a companion plan only when requested or when the detail warrants a separate file.

Record the decisions an implementer needs to start: scope, behavior, affected files, and acceptance checks.

First read repo conventions: planning dirs, nearby docs, README/CONTRIBUTING, and up to four relevant existing artifacts. Then inspect the scoped entry points and interfaces, representative callers and tests, and the current diff when relevant. Follow the local artifact style unless it produces filler.

Resolve paths before writing:
- primary: `out_path`, matching convention, or `.plan/<slug>.md`
- companion plan, when needed: repo convention or `<primary-stem>-plan.md`

The primary artifact must answer the questions an implementer would otherwise have to ask: what problem is being solved, what behavior changes, what design decisions are already made, what files or modules are implicated, what acceptance signal proves it works, and what is deliberately out of scope.

Implementation steps, whether inline or in a companion plan, must break the work into reviewable end-to-end chunks. Each chunk must ship observable behavior or a usable capability through a real path, with a checkable signal. No helper-only chunks, no "write tests" chunks, no vague cleanup phases unless they unblock named behavior. Carry the steps through rollout and cleanup when the change needs them, and mark uncertain steps.

Name the narrowest check that proves each acceptance criterion. Plan broad suites, CI, or live/E2E checks only for shared contracts, infrastructure, auth, persistence, or concurrency risk.

Use repo vocabulary. Do not invent owners, dates, milestones, external references, fake trade-offs, generic risks, or empty sections. If a section would say nothing useful, omit it.

Use a stated reversible assumption for routine decisions. If a missing answer would materially change the plan, ask one focused question and develop the grounded portions while waiting. Keep dependent decisions open until the answer arrives.

For a plan-only request, report what was written and where. Continue into implementation when the user already authorized it.
