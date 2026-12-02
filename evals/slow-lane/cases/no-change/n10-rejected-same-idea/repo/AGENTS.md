# Agent notes: ledgerflow

A Python batch pipeline that loads bank exports into a ledger table.

1. Keep each pipeline step a pure function from rows to rows.
2. Money is `decimal.Decimal`, never `float`.
3. Never commit credentials or real bank exports.
