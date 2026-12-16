# Tasks: Claude jail argument forwarding

**Input**: spec.md and plan.md in this directory.

## Setup

- [x] T001 Allocate and verify sibling worktree 039 after inspecting branches, worktrees and existing specs.
- [x] T002 Complete spec.md, checklists/requirements.md and plan.md; review constitution and requirement coverage before applying code.

## User Story 1 — Resume Claude through the jail

- [x] T003 [US1] Add trailing OsString arguments and direct command forwarding in agentix-jails/src/jail/main.rs (FR-001–FR-004).
- [x] T004 [US1] Add actual launcher regression coverage in agentix-jails/tests/claude_jail.rs for resume, boundaries, dangerous mode and existing invocation (FR-001–FR-005).
- [x] T005 Reverse only the original agent changes in master and verify pre-existing files are preserved.

## Validation

- [x] T006 Run crate tests, formatting and Clippy through the Nix workspace-tests shell; record results in verification.md.
- [ ] T007 Run canonical nix build .#claude-jail and verify packaged help exposes forwarded arguments.
- [ ] T008 Run full workspace tests and Clippy before merge; record CI status before merge.

## Dependencies and execution

T001 → T002 → T003 → T004 → T005 → T006 → T007. T008 is a required merge gate. No parallel agents, merge, push or deployment are part of this task.

## Consistency review

FR-001–FR-004 map to T003/T004; FR-005 is checked by diff review and existing jail coverage. Acceptance scenarios map to the launcher regression and package checks. Workspace/CI gates are explicitly retained. No unresolved requirement conflicts.
