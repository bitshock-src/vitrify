# TDD schema: what an SDD takes from a TDD

This schema does not teach how to write a technical design document (TDD). It defines what an SDD (`vitrify schema sdd`) takes from one, section by section, and so what a TDD must contain, and keep stable, to be ready for SDD authoring.

| | TDD | SDD |
|---|---|---|
| Records | the why: problem, goals, architecture, rationale, rejected alternatives | the what and exactly how: pins, ownership, frozen contracts, units, commands |
| Changes by | revisions the human approves | edits in place, committed and then built |
| Read by | reviewers and the SDD's author | every coding session, through a bounded reading set |

A session never reads the TDD: what a unit needs is copied into the SDD exactly, and the SDD cites `TDD §n` for the why. "§n" below is a section of the TDD; "SDD §n" is a section of the SDD schema.

## Front matter

```yaml
---
tdd: checkout
title: Checkout
status: Approved
---
```

- `tdd`: the TDD's slug, `[a-z0-9-]+`; `vitrify new sdd <slug>` finds the TDD whose slug it is. `title`: its name. `status`: `Draft`, `In Review` or `Approved`. Lint reports a missing key or another status, in every SDD that names the TDD.
- An SDD names its TDD by path (`tdd:`); no revision is pinned. An Active SDD needs its TDD Approved, so setting a TDD back to `In Review` for a revision stops its SDDs building until it is Approved again.
- Only the human who owns the design sets `Approved`.
- Section numbers §1 to §6 are stable: SDD text cites them. New material appends; removed material leaves its number unused.
- One TDD may drive several SDDs, whose scope roots are disjoint.

## The consumption map

| TDD section | Feeds | What the SDD's author takes |
|---|---|---|
| §1 Context and Scope | Overview | the scope boundary; measurable goals become rows and tests |
| §2 High-Level Architecture | `scope_roots`, `owns`, contracts, `depends_on` | components become owned paths; every cross-component edge becomes exactly one contract |
| §3 Detailed Technical Design | contract bodies, Implementation | exact schemas, signatures and error codes; algorithms and edge cases |
| §4 Cross-Cutting Concerns | Ground Rules, Technology Decisions, commands | conventions as imperatives; pinned technologies; thresholds as checks |
| §5 Execution and Rollout | `depends_on`, migration units | which SDD's code another reads; what must be built to migrate |
| §6 Alternatives and Technical Debt | prohibitions, closed doors, later units | what must not be reopened; what arrives later as new units |

## 1. Context and Scope

Problem statement, goals and non-goals.

- **Scope boundary.** The SDD's Overview states what is in and out, from §1's goals and non-goals. A non-goal never becomes a unit, and a unit with no grounding in a goal is a defect.
- **Measurable goals.** A goal stated as a number ("p95 under 120 ms") becomes a Verification row or part of Test. A goal no check can decide comes back as a question.
- **Cited, never copied.** The SDD points at §1 with one-line citations.

## 2. High-Level Architecture

The component inventory and the diagram of how components connect.

- **Components become owned paths.** Each component maps to scope roots and to the `owns` of the units that build it. A component whose responsibility is vague here becomes overlapping ownership there.
- **Edges become contracts.** Every edge that crosses a component boundary is named, because each becomes exactly one contract (SDD §5). The SDD's author derives the contract list from §2 alone; §3 fills the bodies. An edge the diagram implies but never names becomes code crossing a boundary with no contract.
- **Components in other scopes.** A component another SDD builds, whose code this one imports, installs or runs, becomes a `depends_on` entry; one this scope only reads through an interface becomes a consumed `<slug>:C-###`.
- **Hosting and frameworks** feed Technology Decisions, cited as `TDD §2.n`.

## 3. Detailed Technical Design

Data models, schemas, API specifications, algorithms. The most consumed section, and the strictest:

- **Schemas and interfaces become contract bodies.** A contract freezes exactly what §3 specifies: module paths, names, field types, ranges, nullability, units, error codes, ordering. Sessions generate side by side and see contracts, not each other's code, so "TBD at implementation time" here becomes a mismatch there.
- **Algorithms and edge cases** become the steps of units' Implementation, with exact paths and signatures added in the SDD.
- **The precision ladder.** Where §3 is silent on a local choice (a retry count, a buffer size), the SDD's author decides it and records a `D-###`. Where §3 is ambiguous, contradicts itself or conflicts with a contract, the SDD records a `Q-###`, blocks only the units it affects, and waits for a revision of the TDD.

## 4. Cross-Cutting Concerns

Security, observability, performance, compliance.

- **Conventions** become Ground Rules, as imperatives every unit obeys: "every log line is JSON with `trace_id`". A value stated here ("TLS 1.3") is copied exactly.
- **Technology constraints** become Technology Decisions rows, with exact versions chosen in the SDD.
- **Thresholds** become checks: latency targets and error budgets become rows or tests with numeric pass conditions. "Fast enough" cannot become a check and comes back as a question.
- **Build and test tooling** named here feeds the SDD's commands.

## 5. Execution and Rollout

Migration strategy, release sequence, rollback. Units have no order: every unit that needs code is generated at once, so §5 feeds SDD `depends_on` and migration units, not an execution order.

- **What must exist before what**, across scopes, becomes `depends_on` between SDDs: the SDD whose commands read another's code depends on it. Within one SDD, contracts carry what one unit needs of another, and nothing is sequenced.
- **Migration and rollback artifacts** that the build must deliver (a data migration, a feature flag, a compatibility shim) become units with requirements like any other.
- **Release procedure** stays operational documentation; the SDD tracks what is built.

## 6. Alternatives and Technical Debt

- **Rejected alternatives are closed.** Each is a named decision with its reason, so the SDD can cite it in a prohibition ("do not add a cache: rejected, TDD §6.1"). No `D-###` and no answer to a `Q-###` reopens one; only a revision of the TDD does.
- **Accepted debt is deferred scope.** Each item is absent from the SDD now and arrives later, through a revision, as new units and contracts.

## The feedback loop

1. **Forward.** The SDD is derived from the Approved TDD; every consequential decision cites `TDD §n` or records a `D-###`.
2. **Backward.** Building reveals a gap: the SDD records a `Q-###`, blocks the units it affects, and the rest builds. SDD text never asks for a TDD change.
3. **Resolution.** The TDD goes to `In Review`, is revised, and is Approved again by the human. The SDD's text is then edited in place to match, the question resolved, and the units whose reading sets changed regenerate.

A local choice the TDD never needed to make takes the short way: a `D-###`, with no revision.

## Readiness checklist

Each line is pass or fail, before SDD authoring starts:

```markdown
- [ ] Front matter has `tdd`, `title` and `status`; status is Approved
- [ ] Sections §1 to §6 are present and numbered as this schema numbers them
- [ ] §1 states non-goals, and every measurable goal carries its number
- [ ] §2 names every component and every cross-component edge
- [ ] §3 is exact enough to freeze: schemas, names, error codes, orderings; no "TBD"
- [ ] §4 states thresholds as numbers a check can decide
- [ ] §5 says which scopes read which others' code, and what migration must be built
- [ ] §6 names each rejected alternative with its reason
- [ ] No implementation state: no task lists, progress or commands
```

The test for any sentence: could the SDD's author turn it into a pin, a contract line, a requirement or a check without asking anyone? If not, sharpen it, or expect it back as a question.
