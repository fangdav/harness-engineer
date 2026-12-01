from pricing.basket import total


def test_total_adds_prices():
    assert total([100, 250]) == 350
