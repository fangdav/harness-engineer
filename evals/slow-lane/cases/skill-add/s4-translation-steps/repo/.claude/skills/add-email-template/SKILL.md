---
name: add-email-template
description: Adds a new transactional email to acme-shop-emails. Use when asked to create a new email.
---

# Add an email template

1. Copy `emails/templates/order_shipped.txt` to `emails/templates/<event>.txt`.
2. Wrap every customer-facing string in `_()`.
3. Add the event name to `EVENTS` in `emails/events.py`.
4. Add a render test under `tests/` using the sample order.
5. Run `just test`.
