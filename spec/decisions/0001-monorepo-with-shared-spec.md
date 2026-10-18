# 0001 – One repository, shared spec as source of truth

- Status: decided
- Date: 2026-10-18

## Context

Open Notes will have several components: Android (exists), sync backend, Linux, iOS, macOS,
Windows and web clients. They must agree on the note format, encryption and sync protocol.

## Decision

All components live in one git repository (`open-notes/`), one top-level folder per component.
`spec/` holds the cross-platform specifications and `spec/test-vectors/` the fixtures every
component must pass in its own tests. A change to a shared format updates spec, test vectors and
all affected components in the same commit where possible.

## Consequences

- Cross-cutting changes are atomic and easy to review.
- Each component keeps its own native build (Gradle, Xcode, …) inside its folder.
- Shared code (e.g. `:core` as Kotlin Multiplatform) can later move to a top-level folder.
