from cartlib.discount import Discounts


def test_available():
    d = Discounts()
    assert d.available() == ["SAVE10", "SAVE25"]
    d.apply(1000, "SAVE10")
    assert d.available() == ["SAVE25"]
