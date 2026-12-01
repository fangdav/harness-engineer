# Laptop settings: no DATABASE_URL needed, a throwaway SQLite file.
import os

os.environ.setdefault("DATABASE_URL", "unused")

from .base import *  # noqa: E402,F403

DATABASES = {"default": {"ENGINE": "django.db.backends.sqlite3", "NAME": "local.sqlite3"}}
