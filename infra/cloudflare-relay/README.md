# Cloudflare relay adapter

A WebSocket + Durable Object relay implementing the synchronization event
protocol in `docs/EVENT_PROTOCOL.md`. It is a dumb ordered log: it stores
opaque event envelopes, assigns sequence numbers, replays after a client
cursor, and fans out live events.

## Deploy

Requires a Cloudflare account (not available in the development environment
where this was written, so deployment is not yet validated).

```powershell
npm install -g wrangler
wrangler login
cd infra/cloudflare-relay
npx wrangler deploy

# Protect the relay with a bearer token
npx wrangler secret put RELAY_TOKEN
```

Then point a replica at it:

```powershell
poc sync-relay --url wss://poc-sync-relay.<account>.workers.dev/relay `
               --peer operator-a --token <RELAY_TOKEN>
```

The other operator uses the same URL with `--peer operator-b`.

## Protocol

- Connect: `GET /relay?peer=<name>&cursor=<last_seq>` with
  `Authorization: Bearer <RELAY_TOKEN>`.
- Server frames: `ready`, `event`, `appended`, `acknowledged`, `error`.
- Client frames: `append` (an `EventEnvelope`), `ack`.

Sequence numbers are durable in Durable Object storage. The relay keeps the
last 5000 events; clients keep local copies and can re-seed from a peer
snapshot if they fall further behind.

## Limitations

- The Durable Object uses in-memory WebSocket tracking (no hibernation API), so
  connected sockets are lost when the object is evicted; clients reconnect with
  their cursor.
- Append handlers are serialized with a promise chain inside one object
  instance; storage operations are asynchronous but ordered.
- Cloudflare Access in front of the Worker is recommended in addition to the
  relay token.
- Current Cloudflare limits and pricing must be checked before relying on it;
  the PRD explicitly warns not to assume free usage is unlimited.

Rivet stores relay cursors per endpoint. Upgrading from a build that used a
single cursor replays the retained history once. Rivet deduplicates known
events. A replay gap leaves the last contiguous cursor in place and prompts
the operator to retry or recover from a peer snapshot.
