from decimal import Decimal

from pricing.rounding import round_money


def test_half_rounds_up():
    assert round_money(Decimal("2.345")) == Decimal("2.35")
