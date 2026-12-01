import { parse } from "./acme_wholesale.ts";

Deno.test("parses the wholesale fixture", async () => {
  const csv = await Deno.readTextFile("fixtures/acme_wholesale.csv");
  if (parse(csv).length !== 2) throw new Error("expected two rows");
});
