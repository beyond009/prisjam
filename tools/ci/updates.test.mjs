// Telling a newer release from the one running (app/src/updates.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { newer } from "../../app/src/updates.ts";

test("versions compare by number, part by part", () => {
  assert.equal(newer("0.1.6", "0.1.5"), true);
  assert.equal(newer("0.1.10", "0.1.9"), true);
  assert.equal(newer("0.2.0", "0.1.99"), true);
  assert.equal(newer("1.0", "0.9.9"), true);
});

test("the same or older is not newer, and a leading v is ignored", () => {
  assert.equal(newer("0.1.5", "0.1.5"), false);
  assert.equal(newer("v0.1.5", "0.1.5"), false);
  assert.equal(newer("0.1.4", "0.1.5"), false);
  assert.equal(newer("0.1", "0.1.0"), false);
  assert.equal(newer("v0.1.6", "0.1.5"), true);
});
