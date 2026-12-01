from reports import daily_sales


def test_one_row_per_day():
    assert len(daily_sales.build(["2026-11-01", "2026-11-02"])) == 2
