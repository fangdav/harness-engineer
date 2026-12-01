# Testing

- Unit tests sit next to the code as `*.test.ts`; API tests live in `test/api/`.
- Run unit tests with `npx vitest run src`.
- Never hit the network in a test; use the fakes in `test/fakes/`.
- A test that needs the time takes a clock as an argument.
