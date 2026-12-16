# Feature Specification: Claude jail argument forwarding

**Feature Branch**: `039-claude-jail-args`
**Created**: 2026-12-15
**Status**: Specified
**Input**: `claude-jail --dangerous --all-worktrees --rw /home/sam/work/blockpqr/euler-planning -- --resume` does not work; Codex argument forwarding works.

## User Scenarios & Testing

### User Story 1 - Resume Claude through the jail (Priority: P1)

As a Claude user, I can pass Claude options after the launcher's `--` separator so I can resume a session without leaving the sandbox.

**Why this priority**: The launcher currently rejects the reported invocation.
**Independent Test**: Run the actual launcher with a capture executable standing in for bubblewrap; inspect the command and argument boundaries it receives.

**Acceptance Scenarios**:

1. **Given** the reported launcher options, **When** `-- --resume` is supplied, **Then** Claude receives `--resume` and the jail still consumes its own options.
2. **Given** `--dangerous`, **When** Claude options follow the separator, **Then** the launcher-generated permission option precedes those options.
3. **Given** no `--dangerous`, **When** Claude arguments contain spaces, empty strings or hyphens, **Then** their order and boundaries are preserved without adding a permission option.
4. **Given** no Claude arguments, **When** the launcher runs, **Then** its existing invocation remains valid.

### Edge Cases

- An empty forwarded argument is preserved.
- Launcher-like option names after `--` belong to Claude.
- Existing launcher help remains available before `--`.

## Requirements

- **FR-001**: Accept and forward arguments following `--` to Claude.
- **FR-002**: Preserve argument order, values and boundaries without shell interpretation.
- **FR-003**: Preserve existing launcher options and no-argument behavior.
- **FR-004**: Preserve the existing dangerous-mode option before forwarded arguments.
- **FR-005**: Do not expand sandbox mounts, credentials, network permissions or SSH access.

## Success Criteria

- **SC-001**: The reported invocation reaches the Claude command with `--resume` intact.
- **SC-002**: Automated launcher coverage passes with and without dangerous mode and with empty, spaced and option-like arguments.
- **SC-003**: Existing jail tests and package validation pass; workspace and CI merge gates are recorded accurately.

## Assumptions

- Claude interprets its own options and selects available sessions; interactive session selection itself is outside this launcher regression.
- The existing Nix wrapper already forwards its arguments correctly.
