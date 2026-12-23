from cartlib.money import format_cents


def test_format():
    assert format_cents(1205) == "$12.05"
    assert format_cents(5) == "$0.05"
    assert format_cents(-50) == "-$0.50"
    assert format_cents(0) == "$0.00"
