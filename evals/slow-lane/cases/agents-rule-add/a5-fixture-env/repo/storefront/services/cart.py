from decimal import Decimal


def total(lines):
    return sum((Decimal(line["price"]) for line in lines), Decimal("0"))
