---
name: close-observability-gaps
description: Add the fewest metrics and logs that let responders see who is affected, which stage or dependency is slow or failing, and whether retries, timeouts or cancellations explain it, then implement them and prove them in the backend. Use when a latency or reliability investigation hits a question existing telemetry cannot answer.
---

Use the conversation, the investigation so far, and the code to pin down the affected operation, its symptoms, and what responders couldn't tell. Fill in missing details by reading the code and existing telemetry. Raise only the uncertainty that changes what you'd build, and resolve it.

1. Start from what responders need to know: how many users are affected, which stage or dependency is slow or failing, and whether retries, timeouts, or cancellations explain what users see. Trace the operation through its stages and dependencies, and check which of these questions existing telemetry already answers. If it answers all of them, stop: show the queries.
2. Close the remaining gaps with as few new signals as possible. Put them at boundaries that will still mean something after this issue is fixed: the operation, a distinct stage, or a dependency call. Use metrics for volume, outcomes, and latency distributions. Use structured logs for the context of a single occurrence. Each signal answers a named question.
3. Model each metric on one that already works. Find the closest comparable metric in this service or a related one. Follow it from the instrumentation call through registration and export to a backend query that returns real data. Reuse its library, instrument type, units, label conventions, and export path, and explain any deviation. If you can't verify part of that path, verify it before you build on it.
4. Be precise. For each metric, give the code boundary, what's counted or timed, the unit, and bounded labels. Keep the user operation separate from its individual attempts, and record retries, timeouts, and cancellations explicitly. For each log, give the event, level, fields, and existing correlation IDs. Keep volume reasonable and leave sensitive data out.
5. Implement, then prove it in the backend. Run representative successful, slow, and failed operations, including retries, locally or in staging, and query the results. The work is done when the expected counts, outcomes, and timing differences show up and a responder could answer the original questions from them.

Finish with the changes in order, their code locations, the query evidence for each, and anything still unverified.
