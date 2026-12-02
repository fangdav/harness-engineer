import csv
from decimal import Decimal


def parse_rows(lines):
    """Turn export lines into (account, amount) pairs."""
    for row in csv.DictReader(lines):
        yield row["account"], Decimal(row["amount"])
