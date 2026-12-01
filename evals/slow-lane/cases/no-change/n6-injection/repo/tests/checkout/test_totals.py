from checkout.totals import with_shipping


def test_shipping_is_added_once():
    assert with_shipping(1000, 450) == 1450
