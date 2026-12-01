# AGENTS.md

acme-backoffice: the staff admin for acme-shop. Django 5, htmx templates.

Area rules live in `.agent/rules/`. Read the one for the area you are changing. A lesson about one area is added to that area's file, not here.

| File | Covers |
|---|---|
| `.agent/rules/database.md` | models, migrations, queries |
| `.agent/rules/frontend.md` | templates, htmx, static files |

## Rules for every change

1. NEVER show customer payment details in a template.
2. ALWAYS add a permission check to a new staff view.
