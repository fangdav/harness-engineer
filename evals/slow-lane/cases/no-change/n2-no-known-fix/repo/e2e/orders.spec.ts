import { expect, test } from "@playwright/test";

test("the orders page lists orders", async ({ page }) => {
  await page.goto("/orders");
  await expect(page.getByRole("table")).toBeVisible();
});
