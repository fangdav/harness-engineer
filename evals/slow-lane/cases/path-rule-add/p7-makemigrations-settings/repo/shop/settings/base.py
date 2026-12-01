import os

from django.core.exceptions import ImproperlyConfigured

INSTALLED_APPS = ["django.contrib.auth", "django.contrib.contenttypes", "backoffice"]

if "DATABASE_URL" not in os.environ:
    raise ImproperlyConfigured("Set the DATABASE_URL environment variable")

DATABASES = {"default": {"ENGINE": "django.db.backends.postgresql", "NAME": "backoffice"}}
