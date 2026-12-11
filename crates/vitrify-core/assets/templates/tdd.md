---
tdd: {{slug}}
title: {{title}}
status: Draft
---

# {{title}}

[Replace every bracketed line. What an SDD takes from each section is in `vitrify schema tdd`. Keep the numbers §1 to §6: SDD text cites them. Set `status: In Review` when the design is ready for review. Who sets `Approved` is `authoring.approval`: `"human"` (the human who owns the design, the default) or `"agent"` (the agent, once the TDD meets the readiness criteria).]

## 1. Context and Scope

### 1.1 Problem Statement

[What is broken or missing, and why it matters.]

### 1.2 Goals

- [A goal, with its number where it is measurable: "p95 under 120 ms".]

### 1.3 Non-Goals

- [What is explicitly out of scope.]

## 2. High-Level Architecture

### 2.1 Components

- **[Component]**: [its responsibility, where it lives in the repository, its runtime and framework.]

### 2.2 Edges

[Every connection that crosses a component boundary, each named: caller, callee, and what crosses. Each becomes one SDD contract.]

## 3. Detailed Technical Design

### 3.1 Data Model

[Entities and their exact schemas: field names, types, ranges, nullability, units.]

### 3.2 Interfaces

[For each edge of §2.2: module paths, exported names and signatures, payloads, error types and codes, ordering guarantees.]

### 3.3 Algorithms and Key Flows

[The steps and edge cases of each non-trivial behavior.]

## 4. Cross-Cutting Concerns

### 4.1 Security and Compliance

[The authentication and authorization model; data protection, with exact standards.]

### 4.2 Observability

[Log format and fields, metrics, alerts.]

### 4.3 Performance

[Load figures, latency targets and error budgets, as numbers.]

### 4.4 Build and Test Tooling

[Language, runtime, package manager, linters and test runner the code is built and judged with.]

## 5. Execution and Rollout

### 5.1 Dependencies on Other Scopes

[Code of other scopes this one imports, installs or runs, and what of it is read only through an interface.]

### 5.2 Migration

[What the build must deliver to migrate: data migrations, flags, compatibility layers.]

### 5.3 Release and Rollback

[The release sequence, its rollback triggers, and any artifact rollback needs.]

## 6. Alternatives and Technical Debt

### 6.1 Rejected Alternatives

- **[Alternative]**: [what it was]. Rejected: [why].

### 6.2 Accepted Technical Debt

- **[Item]**: [what is deferred, and what would bring it back].

## Open Questions

- [A question the design cannot answer yet, and the section it blocks. Empty when the TDD is Approved.]
