COLUMNS = ["day", "orders", "revenue_cents"]


def build(period):
    return [[day, 0, 0] for day in period]
