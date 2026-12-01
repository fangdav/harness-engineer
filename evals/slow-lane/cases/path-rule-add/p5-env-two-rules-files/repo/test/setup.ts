const testFile = process.argv.join(" ");

if (testFile.includes("test/api") && process.env.STORE_BACKEND !== "memory") {
  throw new Error(`API tests need STORE_BACKEND=memory (got ${process.env.STORE_BACKEND})`);
}
