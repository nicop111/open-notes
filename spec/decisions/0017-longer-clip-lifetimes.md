# 0017 – Longer clip lifetimes, 24 hours by default

- Status: decided (requested by the owner, steps chosen by Claude)
- Date: 2026-10-28

## Context

Decision 0010 let clips live 1 minute to 24 hours, 1 hour by default. The owner asked for
24 hours as the default and lifetimes up to one month in reasonable steps, and for the lifetime
to be chosen only in the settings, no longer on the clipboard page.

## Decision

- `clipLifetimeMinutes` (FORMAT.md, "Settings") now ranges from 1 to 43200 (one month = 30 days);
  the default for an unset field is 1440 (24 hours).
- Clients offer the same steps (`CLIP_LIFETIME_CHOICES` in the core): 1, 5, 15, 30 minutes;
  1, 2, 6, 12 hours; 1, 2, 3 days; 1, 2 weeks; 1 month.
- The clipboard page only shows the current lifetime; changing it is in Settings → Clipboard.
- The settings vectors check the effective lifetime (default and clamping).

## Consequences

- Same format version: the field and its meaning stay; only the range and the default change.
- Older clients clamp longer lifetimes to 24 hours and use 1 hour where the field is unset, so
  until they are updated a clip they create may expire sooner than on newer clients. Expiry
  itself is driven by each clip's `expiresAt`, so a long-lived clip from a new client is kept as
  long on old clients and the server.
