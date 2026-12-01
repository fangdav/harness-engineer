from decimal import Decimal

from storefront.services.cart import total


def test_total_adds_every_line(products):
    assert total(products) == Decimal("31.50")
