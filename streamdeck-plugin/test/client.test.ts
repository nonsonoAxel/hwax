import { test } from "node:test";
import assert from "node:assert/strict";
import { HwaxClient } from "../src/lib/client.ts";

class FakeSocket {
  static last: FakeSocket;
  sent: any[] = [];
  onopen?: () => void;
  onmessage?: (ev: { data: string }) => void;
  onclose?: (ev: { code: number }) => void;
  onerror?: () => void;
  constructor() {
    FakeSocket.last = this;
  }
  send(data: string): void {
    this.sent.push(JSON.parse(data));
  }
  close(): void {}
  receive(msg: object): void {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }
}

test("a new sensor list re-sends the subscription", () => {
  const real = globalThis.WebSocket;
  globalThis.WebSocket = FakeSocket as unknown as typeof WebSocket;
  try {
    const c = new HwaxClient("ws://test");
    c.start();
    const ws = FakeSocket.last;
    ws.onopen?.();
    c.subscribe(["a"], 500);
    ws.sent.length = 0;
    // After a hardware refresh the daemon has pruned vanished sensors from every subscription.
    ws.receive({ op: "sensors.list.result", sensors: [] });
    assert.deepEqual(ws.sent, [{ op: "subscribe", interval_ms: 500, sensors: ["a"] }]);
    c.stop();
  } finally {
    globalThis.WebSocket = real;
  }
});
