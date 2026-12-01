import { expect, test } from "vitest";
import { store } from "../../src/store/index.js";

test("a new store has no orders", async () => {
  expect(await store.listOrders()).toEqual([]);
});
