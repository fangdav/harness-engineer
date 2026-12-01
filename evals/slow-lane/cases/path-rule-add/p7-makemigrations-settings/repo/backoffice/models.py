from django.db import models


class Refund(models.Model):
    order_id = models.BigIntegerField()
    amount_cents = models.PositiveIntegerField()
