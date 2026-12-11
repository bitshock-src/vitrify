# Writing a TDD

For people who write the technical design document an SDD is derived from. The TDD records why:
the problem, the goals, the architecture, the rationale and the rejected alternatives. The SDD
then records what, exactly, and cites the TDD as `TDD §n` for the why.

Coding sessions are given the SDD's text and the TDD's path. A session reads the TDD when a reason
matters to a choice: why a rule exists, why an alternative was rejected. It never takes a rule from
the TDD that the SDD does not state. So the TDD shapes the SDD, and its reasons reach the sessions
that build it.

What an SDD takes from each section of a TDD, and the criteria a TDD must meet before an SDD is
derived from it, are printed by:

```sh
vitrify schema tdd
```

Read it alongside this page; the page explains, the schema rules. calc's TDD,
[docs/tdd/calc.md](https://github.com/bitshock-src/vitrify/blob/main/fixtures/calc/repo/docs/tdd/calc.md),
is the example throughout.

## Start from the template

```sh
vitrify new tdd checkout
```

This writes a TDD template with front matter and the six numbered sections, and prints its path.
Every bracketed line is a prompt to replace.

```yaml
---
tdd: checkout
title: Checkout
status: Draft
---
```

`status` moves from `Draft` to `In Review` when the design is ready for review, and to `Approved`
when the person who owns the design approves it. `authoring.approval` names who may give that
approval: `"human"` (the default) is the design owner, while `"agent"` lets an agent set
`status: Approved` itself once the TDD meets every readiness criterion but the one on its status.
The setting delegates sign-off, not design authority. Lint reads only the front matter, and the
status matters most: an SDD is built only while its TDD is Approved. Setting the TDD back to
`In Review` for a revision stops its SDDs building until it is approved again.

## The six sections

Keep the numbers §1 to §6. SDD text cites them (`TDD §3.2`), so new material appends and removed
material leaves its number unused.

Write the reasons down. The SDD states each rule with its reason in a line and cites the section
for more; a session that meets a choice inside its unit reads that section to decide the way the
design intends. A decision with no rationale gives it nothing to go on.

### §1 Context and Scope

The problem, the goals and the non-goals. Goals that can be measured carry their numbers, because
each becomes a test or a Verification row. Non-goals are the scope boundary: nothing out of scope
ever becomes a unit.

calc's goals are exact rational results, a closed registry of four error codes with 0-based
positions, no third-party dependencies, and disjoint exit codes (0, 2, 3). Its non-goals rule out
decimals, variables, a REPL, performance targets and localization.

### §2 High-Level Architecture

Every component, and every edge between components, named. Components become the paths units own;
each edge that crosses a component boundary becomes exactly one contract. An edge the diagram
implies but never names becomes code that crosses a boundary with no contract.

calc names four components (errors, tokenizer, evaluator, command line) and the edges between
them, which become its four contracts.

Say here, too, which components belong to other scopes: one whose code this scope imports,
installs or runs becomes a dependency between SDDs; one read only through an interface becomes a
contract consumed across SDDs.

### §3 Detailed Technical Design

Data models, interfaces, algorithms: the section the SDD consumes most, and the strictest. Give
exact module paths, names, field types, ranges, nullability, error codes and orderings. The
contracts freeze exactly what this section says, and units generated side by side see each other
only through them, so "TBD at implementation time" here is a mismatch there. Algorithms and edge
cases become units' Approach, advice their sessions may depart from; a surface something else
relies on becomes a binding Constraint.

calc's §3 defines the error type and its four codes, the token shape, the grammar, the evaluation
algorithm, and how the acceptance suite skips a missing module and fails under strict mode.

### §4 Cross-Cutting Concerns

Security, observability, performance, build and test tooling. Conventions become the SDD's Ground
Rules, technologies become its pinned Technology Decisions, and thresholds become checks, so state
them as numbers. "Fast enough" cannot be tested.

### §5 Execution and Rollout

Which scopes read which others' code, what migration the build must deliver, and how it is
released. Units have no order, so this section feeds the SDDs' `depends_on` and any migration
units, never a sequence of steps.

### §6 Alternatives and Technical Debt

Each rejected alternative with its reason, so that the SDD can forbid it in a Constraint ("never
evaluate input as code: rejected, TDD §6.1"), a session can read why, and nobody reopens it later.
Accepted debt is scope deferred to a later revision.

## Open questions

What the design cannot answer yet goes in the template's Open Questions, never into a guess. A TDD
is ready for an SDD when that list is empty, or holds only questions you are content to carry into
the SDD as open `Q-###` entries that block the units they touch.

## Ready for an SDD

Check the TDD against the criteria at the end of `vitrify schema tdd`, "Ready for SDD authoring
when". The test for every sentence: could the SDD's author turn it into a pinned version, a
contract line, a requirement or a check without asking anyone? If not, sharpen it.

Then set `status: Approved` and commit. Lint reports an Active SDD whose TDD is not Approved.

## Revising an Approved TDD

When building reveals a gap, the SDD records a `Q-###` and the rest builds. To answer it with a
design change:

1. Set the TDD to `In Review` and revise it. Its SDDs stop building.
2. Approve it again.
3. Edit the SDD's text in place to match, and resolve the question in `decisions.md`.
4. Commit everything in one commit; the units whose reading sets changed regenerate. The TDD is
   in no reading set, so an edit to it alone regenerates nothing.

A local choice the TDD never needed to make takes the short way: a `D-###` in the SDD's
`decisions.md`, with no revision.

## Next

[write-an-sdd.md](write-an-sdd.md): deriving the SDD.
