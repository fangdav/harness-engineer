from decimal import Decimal

from ledgerflow.load import parse_rows


def test_parse_rows():
    lines = ["account,amount", "acct-1,10.50"]
    assert list(parse_rows(lines)) == [("acct-1", Decimal("10.50"))]
