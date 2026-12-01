import type { Cart } from "../generated/types.js";

export async function getCart(id: string): Promise<Cart> {
  return { id };
}
