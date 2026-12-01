import { memoryStore } from "./memory.js";
import { postgresStore } from "./postgres.js";

export const store = process.env.STORE_BACKEND === "memory" ? memoryStore() : postgresStore();
