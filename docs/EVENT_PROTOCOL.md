# Event protocol (v1)

The synchronization protocol is provider-independent. Tailscale, a Cloudflare relay, or the
bundled peer-directory transport only move opaque JSON lines; they do not interpret events.

## Envelope

```json
{
  "event_id": "8a1f0f6e-4c6a-4f1e-9b6c-0b9f1f2a3c4d",
  "project_id": "proj-compiler",
  "actor_id": "operator-a",
  "actor_type": "operator",
  "entity_type": "requirement",
  "entity_id": "CMP-002",
  "operation": "status_changed",
  "payload": {
    "snapshot": { "...": "full Requirement JSON" },
    "verification": { "...": "optional VerificationRecord JSON" }
  },
  "entity_version": 3,
  "created_at": "2026-12-07T18:44:05.948872200+00:00",
  "schema_version": 1
}
```

- `actor_type` is `operator`, `automation`, or `agent`.
- `event_id` is globally unique (UUID v4).
- `project_id` is optional for global records.
- `schema_version` is the protocol version (`EVENT_SCHEMA_VERSION` in `poc-core`).

## Payload convention

v1 is state-based: `payload.snapshot` contains the current serialized entity. Applying an event
upserts that snapshot into the replica. This keeps replay deterministic and makes conflict
resolution understandable to a human.

Supported replicated entity types in this build:

| `entity_type` | Snapshot type |
| --- | --- |
| `student` | `Student` |
| `project` | `Project` |
| `requirement` | `Requirement` (+ optional `verification`) |
| `action_item` | `ActionItem` |
| `note` | `HandoffNote` |
| `browser_profile` | `BrowserProfile` (metadata only; no cookies, tokens or profile bytes) |

`browser_profile` events are keyed by student id and carry operator-confirmed session
metadata plus status. On a replica they only update a browser-profile row that already
exists for the same device; they never create a launchable profile or modify a
WebView2 profile directory. The event protocol version stays at 1.

Verification evidence travels with a requirement status event so a peer never displays
`verified` without the evidence record.

## Version and ordering rules

Each entity has a version in `entity_versions`.

- A locally recorded event takes `current + 1` and advances the local version immediately.
- An incoming event applies only when `incoming == current + 1`.
- `incoming <= current`: if the event id was already seen, it is a **duplicate**; otherwise it is
  an **explicit conflict** (two different events claim the same version).
- `incoming > current + 1`: stored in `event_pending` and applied automatically once the missing
  earlier events arrive.
- No last-write-wins. Conflicts are listed for manual resolution: `keep_local` marks the peer
  event as seen; `accept_remote` applies the peer snapshot and advances the version.

## Idempotency

`event_inbox.event_id` is the primary key. Re-delivery of any event is harmless. Outbox rows are
unique on `(entity_type, entity_id, entity_version)`.

## Transport adapter contract

An adapter must:

1. Deliver JSONL envelopes durably (at-least-once).
2. Never inspect or mutate payloads.
3. Tolerate duplicates and arbitrary ordering.
4. Survive being offline; the outbox retains events until marked synced.

The bundled `sync_with_peer` adapter appends pending events to `outbox-<peer>.jsonl` in a shared
directory and imports other peers' files. It marks events synced once handed to the transport.
A Tailscale or Cloudflare adapter implements the same exchange using the same envelopes.

## Versioning policy

- Adding optional envelope fields is backward compatible.
- Changing `payload` meaning, removing fields, or changing application semantics requires a new
  `schema_version` and a documented migration path.
- Unknown schema versions are rejected with `UnsupportedSchemaVersion`, never guessed.

## Secrets

Event payloads must never contain tokens, passwords, private keys, or environment values.
Credential references (not credentials) may appear in snapshots. Diagnostics redaction is a
second line of defence, not a substitute.
