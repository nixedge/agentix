# Implementation Plan: Claude jail argument forwarding

**Branch**: `039-claude-jail-args` | **Date**: 2026-12-15 | **Spec**: [spec.md](spec.md)

## Summary

Add the missing Claude argument collection and forward it to the existing bubblewrap command. Keep argument boundaries intact and retain the existing generated dangerous-mode option.

## Technical Context

Rust 2021; existing clap 4 derive parser, OsString argument vector and process::Command. Linux CLI; no storage, new dependencies, libraries or listeners. Existing Nix workspace-tests shell supplies the toolchain. Existing claude-jail package is the deliverable. Argument handling remains linear in the number of supplied arguments.

## Research and Design

Local investigation: agentix-jails/src/jail/main.rs lacks both a trailing argument field and forwarding after the generated permission option. The Nix wrapper in perSystem/packages.nix already uses "$@". codex-jail and ax-jail demonstrate the existing clap trailing_var_arg/allow_hyphen_values convention. Use that convention with Vec<OsString>, then extend the command vector directly. No shell or string joining is introduced.

The CLI contract is `claude-jail [JAIL_OPTIONS] -- [CLAUDE_ARGS...]`; the launcher adds its existing permission option before CLAUDE_ARGS when requested. No persistent data model or API contract changes are needed.

Regression coverage will launch the real binary against a fake bubblewrap that returns NUL-delimited arguments. Cover --resume alone, a session argument with spaces, an empty argument, a launcher-like option after --, both dangerous-mode settings, and no forwarded arguments. Preserve existing help handling.

## Constitution Check

Before implementation and after design: library boundaries and local inference policy are unaffected. No new crate, dependency, service, credential, mount, SSH forwarding or network permission is introduced. Existing subscription-wrapper exception remains intact. Nix supplies validation tools; no unsafe code or blocking async work is added. No design exceptions are needed.

Run crate tests, formatting and Clippy through Nix, then canonical `nix build .#claude-jail`. Workspace tests, workspace Clippy and CI remain required before merge; report any gate not run. Do not merge, push or deploy as part of this correction.

## Project Structure

- agentix-jails/src/jail/main.rs: parser and command construction.
- agentix-jails/tests/claude_jail.rs: actual launcher regression.
- specs/039-claude-jail-args/: specification, checklist, plan, tasks and verification.

## Recovery and Execution

The original implementation was incorrectly made in master before specification. Preserve that patch, complete these artifacts first, apply it in this verified sibling worktree, and reverse only that exact patch in master. Move the agent-created regression file; preserve all pre-existing untracked files. This correction does not retroactively make the original workflow compliant.

## Complexity Tracking

No architectural exceptions.
