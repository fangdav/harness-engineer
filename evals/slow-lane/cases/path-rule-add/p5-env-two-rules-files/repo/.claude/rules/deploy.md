# Deploy

- Releases are cut from `main` by the `release` workflow; never tag by hand.
- Staging and production run with `STORE_BACKEND=postgres`, set in the hosting dashboard.
- A schema change ships one release before the code that needs it.
