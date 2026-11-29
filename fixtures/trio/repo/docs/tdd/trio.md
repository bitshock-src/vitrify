---
tdd: trio
title: trio — three small text tools
status: Approved
---

# trio — three small text tools

## 1. Context & Scope

### 1.1 Problem Statement

Scripts that label and summarize short texts each carry their own word splitting and slug rules,
and their results disagree. One small set of tools, shared by every script, settles both.

### 1.2 Goals (In Scope)

- Word splitting and counting, and slugs, as a library (`a`).
- A text summary and a command line over that library (`b`).
- A line, word and character tally with a one-line rendering, packaged in its own directory
  (`pkg`).
- Python 3 standard library only; no third-party dependency anywhere.

### 1.3 Non-Goals (Out of Scope)

- Unicode word segmentation beyond `str.isalnum`; locales; inputs larger than memory.

## 2. High-Level Architecture

### 2.1 System Diagram

    b (summary, CLI) ──imports──► a (words, slug)
    pkg (tally, render)           independent; runs from its own directory

### 2.2 System Components

| Component | Language | Notes |
| --- | --- | --- |
| `a` | Python ≥ 3.10 | package `a` at the repository root |
| `b` | Python ≥ 3.10 | package `b` at the repository root; imports `a` |
| `pkg` | Python ≥ 3.10 | package `tally` under `pkg/`; every command runs from `pkg/` |

## 3. Detailed Technical Design

### 3.1 Data Model & Schema

- A word is a maximal run of characters for which `str.isalnum()` is true.
- A slug is the lowercase ASCII letters and digits of a text, each run of other characters
  replaced by one `-`, with no leading or trailing `-`.
- A tally counts lines (newline characters, plus one for a final line without one), words
  (`str.split()` with no argument) and characters (`len`).

### 3.2 API Specifications & Data Contracts

- `python3 -m b TEXT` prints `words=<n> slug=<slug>` and exits 0; any other argument count prints
  `usage: python3 -m b TEXT` to stderr and exits 2.

### 3.3 Algorithms & Key Flows

- Every function is a single forward scan of its input; nothing is cached.

### 3.4 Verification Harness Design

- Tests use `unittest`. A test whose subject is not built yet skips; with `TRIO_STRICT=1` it
  fails instead, so a Verification row never passes by omission.

## 4. Cross-Cutting Concerns

### 4.1 Security & Compliance

- No input is executed or evaluated as code.

### 4.2 Observability & Telemetry

- None.

### 4.3 Scalability & Performance SLAs

- None.

### 4.4 Code Health

- Every module byte-compiles under `compileall`.

## 5. Execution & Rollout Plan

### 5.1 Migration Strategy

- None: new code.

### 5.2 Release & Deployment Sequence

- `a` before `b`, since `b` imports `a`; `pkg` at any time.

## 6. Alternatives Considered

- A regular-expression word splitter: rejected, `str.isalnum` is enough and has no pattern to
  keep in step.
