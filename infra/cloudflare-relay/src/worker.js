/**
 * Project Operations Cockpit sync relay.
 *
 * A minimal, durable, ordered event log for two operator replicas:
 *  - WebSocket clients connect at /relay?peer=<name>&cursor=<last_seq>
 *  - the relay replays persisted events after the cursor, then streams live ones
 *  - clients append versioned EventEnvelope JSON; the relay assigns a sequence
 *    number, persists it, acknowledges the sender, and fans it out to the others
 *
 * It stores synchronization events only. It is not a file service and does not
 * interpret project records. See docs/EVENT_PROTOCOL.md.
 */

const RETENTION_EVENTS = 5000;

function timingSafeEqual(a, b) {
  if (typeof a !== "string" || typeof b !== "string" || a.length !== b.length) {
    return false;
  }
  let difference = 0;
  for (let index = 0; index < a.length; index += 1) {
    difference |= a.charCodeAt(index) ^ b.charCodeAt(index);
  }
  return difference === 0;
}

function json(value, status = 200) {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/health") {
      return json({ ok: true, service: "poc-sync-relay" });
    }
    if (url.pathname !== "/relay") {
      return new Response("not found", { status: 404 });
    }
    if (request.headers.get("Upgrade") !== "websocket") {
      return new Response("expected websocket upgrade", { status: 426 });
    }
    if (env.RELAY_TOKEN) {
      const authorization = request.headers.get("Authorization") || "";
      const expected = `Bearer ${env.RELAY_TOKEN}`;
      if (!timingSafeEqual(authorization, expected)) {
        return new Response("unauthorized", { status: 401 });
      }
    }
    const id = env.RELAY.idFromName("global");
    return env.RELAY.get(id).fetch(request);
  },
};

export class Relay {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.sockets = new Map();
    this.nextPeerId = 1;
    this.queue = Promise.resolve();
  }

  async fetch(request) {
    const url = new URL(request.url);
    const peer = url.searchParams.get("peer") || "unknown";
    const cursor = Number(url.searchParams.get("cursor") || 0);

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    server.accept();

    const peerId = this.nextPeerId++;
    // Join the append queue so the socket sees replay before live frames.
    const replay = this.queue.then(async () => {
      const meta = (await this.state.storage.get("meta")) || { nextSeq: 1 };
      server.send(
        JSON.stringify({
          type: "ready",
          latest_seq: meta.nextSeq - 1,
          replayed_from: cursor,
        }),
      );

      const entries = await this.state.storage.list({
        prefix: "event:",
        start: `event:${String(cursor + 1).padStart(12, "0")}`,
      });
      for (const entry of entries.values()) {
        server.send(JSON.stringify({ type: "event", seq: entry.seq, event: entry.event }));
      }
      this.sockets.set(server, { id: peerId, peer });
    });
    this.queue = replay.catch(() => undefined);
    await replay;

    server.addEventListener("message", (message) => {
      // Serialize appends so sequence assignment and storage cannot interleave.
      this.queue = this.queue
        .then(() => this.handleMessage(server, message.data))
        .catch((error) => {
          try {
            server.send(JSON.stringify({ type: "error", message: String(error) }));
          } catch {
            /* socket already closed */
          }
        });
    });
    const cleanup = () => this.sockets.delete(server);
    server.addEventListener("close", cleanup);
    server.addEventListener("error", cleanup);

    return new Response(null, { status: 101, webSocket: client });
  }

  async handleMessage(socket, raw) {
    let parsed;
    try {
      parsed = JSON.parse(raw);
    } catch {
      socket.send(JSON.stringify({ type: "error", message: "invalid json" }));
      return;
    }
    if (parsed.type === "append") {
      if (!parsed.event || typeof parsed.event !== "object") {
        socket.send(JSON.stringify({ type: "error", message: "append requires an event" }));
        return;
      }
      const meta = (await this.state.storage.get("meta")) || { nextSeq: 1 };
      const seq = meta.nextSeq;
      meta.nextSeq += 1;
      await this.state.storage.put({
        meta,
        [`event:${String(seq).padStart(12, "0")}`]: {
          seq,
          event: parsed.event,
          receivedAt: Date.now(),
        },
      });

      socket.send(
        JSON.stringify({
          type: "appended",
          event_id: parsed.event.event_id,
          seq,
        }),
      );
      const frame = JSON.stringify({ type: "event", seq, event: parsed.event });
      const sender = this.sockets.get(socket);
      for (const [peerSocket, info] of this.sockets) {
        if (info.id === sender?.id) continue;
        try {
          peerSocket.send(frame);
        } catch {
          this.sockets.delete(peerSocket);
        }
      }

      // Bounded retention; older events are recoverable from peer snapshots.
      if (seq > RETENTION_EVENTS) {
        await this.state.storage.delete(
          `event:${String(seq - RETENTION_EVENTS).padStart(12, "0")}`,
        );
      }
    } else if (parsed.type === "ack") {
      const info = this.sockets.get(socket);
      if (info && Number.isInteger(parsed.seq)) {
        await this.state.storage.put(`ack:${info.peer}`, parsed.seq);
        socket.send(JSON.stringify({ type: "acknowledged", seq: parsed.seq }));
      }
    } else {
      socket.send(JSON.stringify({ type: "error", message: "unknown message type" }));
    }
  }
}
